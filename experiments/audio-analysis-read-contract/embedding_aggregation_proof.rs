const MAX_WINDOWS: usize = 8;
const MAX_DIM: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Recipe {
    model: &'static str,
    weights_revision: u32,
    preprocessing_revision: u32,
    output_revision: u32,
    dim: usize,
}

struct Window<'a> {
    recipe: Recipe,
    index: usize,
    vector: &'a [f32],
}

fn aggregate(recipe: Option<Recipe>, windows: &[Window<'_>], expected: usize) -> Option<Vec<f32>> {
    let recipe = recipe?;
    if !(1..=MAX_WINDOWS).contains(&expected)
        || expected != windows.len()
        || !(1..=MAX_DIM).contains(&recipe.dim)
    {
        return None;
    }
    let mut ordered: Vec<_> = windows.iter().collect();
    ordered.sort_unstable_by_key(|window| window.index);
    let mut sum = vec![0.0_f64; recipe.dim];
    for (index, window) in ordered.into_iter().enumerate() {
        if window.index != index || window.recipe != recipe || window.vector.len() != recipe.dim {
            return None;
        }
        if window.vector.iter().any(|value| !value.is_finite())
            || window.vector.iter().all(|&value| value == 0.0)
        {
            return None;
        }
        for (sum, &value) in sum.iter_mut().zip(window.vector) {
            *sum += f64::from(value);
        }
    }
    for value in &mut sum {
        *value /= expected as f64;
    }
    let norm = sum.iter().map(|value| value.powi(2)).sum::<f64>().sqrt();
    (norm > 0.0).then(|| sum.into_iter().map(|value| (value / norm) as f32).collect())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tag {
    Timbre,
    Mood,
}

#[derive(Clone, Copy)]
struct CalibratedTag {
    recipe: Recipe,
    label: Tag,
    score: f32,
}

fn auto_tag(
    active: Option<Recipe>,
    configured: &[(Tag, f32)],
    observed: Option<CalibratedTag>,
) -> Option<Tag> {
    let (active, observed) = (active?, observed?);
    let &(_, threshold) = configured.iter().find(|(tag, _)| *tag == observed.label)?;
    (active == observed.recipe
        && (0.0..=1.0).contains(&threshold)
        && (threshold..=1.0).contains(&observed.score))
    .then_some(observed.label)
}

#[test]
fn one_exact_model_recipe_and_complete_windows_or_unknown() {
    let recipe = Recipe {
        model: "dummy",
        weights_revision: 1,
        preprocessing_revision: 2,
        output_revision: 3,
        dim: 2,
    };
    let first = Window {
        recipe,
        index: 0,
        vector: &[3.0, 0.0],
    };
    let second = Window {
        recipe,
        index: 1,
        vector: &[0.0, 4.0],
    };
    let expected = vec![0.6, 0.8];
    let complete = [first, second];
    assert_eq!(
        aggregate(Some(recipe), &complete, 2),
        Some(expected.clone())
    );
    assert_eq!(aggregate(Some(recipe), &complete[..1], 2), None);
    assert_eq!(aggregate(None, &complete, 2), None);
    for (recipe, index, vector) in [
        (
            Recipe {
                model: "another",
                ..recipe
            },
            1,
            &[0.0, 4.0][..],
        ),
        (
            Recipe {
                weights_revision: 2,
                ..recipe
            },
            1,
            &[0.0, 4.0][..],
        ),
        (
            Recipe {
                preprocessing_revision: 3,
                ..recipe
            },
            1,
            &[0.0, 4.0][..],
        ),
        (
            Recipe {
                output_revision: 4,
                ..recipe
            },
            1,
            &[0.0, 4.0][..],
        ),
        (recipe, 0, &[0.0, 4.0][..]),
        (recipe, 2, &[0.0, 4.0][..]),
        (recipe, 1, &[0.0][..]),
        (recipe, 1, &[f32::NAN, 4.0][..]),
        (recipe, 1, &[0.0, 0.0][..]),
        (recipe, 1, &[-3.0, 0.0][..]),
    ] {
        let invalid = Window {
            recipe,
            index,
            vector,
        };
        assert_eq!(
            aggregate(
                Some(complete[0].recipe),
                &[Window { ..complete[0] }, invalid],
                2
            ),
            None
        );
    }
    let [first, second] = complete;
    assert_eq!(aggregate(Some(recipe), &[second, first], 2), Some(expected));

    let allowed = [(Tag::Timbre, 0.8)];
    let score = CalibratedTag {
        recipe,
        label: Tag::Timbre,
        score: 0.8,
    };
    assert_eq!(
        auto_tag(Some(recipe), &allowed, Some(score)),
        Some(Tag::Timbre)
    );
    assert_eq!(auto_tag(Some(recipe), &allowed, None), None);
    assert_eq!(auto_tag(None, &allowed, Some(score)), None);
    for unproven in [
        CalibratedTag {
            label: Tag::Mood,
            ..score
        },
        CalibratedTag {
            score: 0.79,
            ..score
        },
        CalibratedTag {
            score: f32::NAN,
            ..score
        },
        CalibratedTag {
            score: 1.01,
            ..score
        },
        CalibratedTag {
            recipe: Recipe {
                output_revision: 4,
                ..recipe
            },
            ..score
        },
    ] {
        assert_eq!(auto_tag(Some(recipe), &allowed, Some(unproven)), None);
    }
}
