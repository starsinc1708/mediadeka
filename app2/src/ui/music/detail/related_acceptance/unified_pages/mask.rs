pub(super) fn measure(
    width: u32,
    height: u32,
    round: bool,
    marked: impl Fn(u32, u32) -> bool,
) -> Result<[u32; 2], &'static str> {
    let (mut x0, mut y0, mut x1, mut y1, mut count) = (width, height, 0, 0, 0u64);
    for y in 0..height {
        for x in 0..width {
            if marked(x, y) {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
                count += 1;
            }
        }
    }
    if count <= 1600 {
        return Err("missing test sleeve in native PNG");
    }
    let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
    if w.abs_diff(h) > 3 {
        return Err("non-square sleeve in native PNG");
    }
    let (dx, dy) = (w / 12, h / 12);
    if [
        (x0 + dx, y0 + dy),
        (x1 - dx, y0 + dy),
        (x0 + dx, y1 - dy),
        (x1 - dx, y1 - dy),
    ]
    .into_iter()
    .any(|(x, y)| marked(x, y) == round)
    {
        return Err("artwork corner mask does not match object kind");
    }
    Ok([w, h])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_missing_stretched_square_and_round_sleeves() {
        let square = |x, y| (10..110).contains(&x) && (15..115).contains(&y);
        let stretched = |x, y| (10..110).contains(&x) && (15..90).contains(&y);
        let circle = |x, y| (f64::from(x) - 59.5).hypot(f64::from(y) - 64.5) <= 50.;
        assert_eq!(measure(155, 160, false, square), Ok([100, 100]));
        assert_eq!(measure(155, 160, true, circle), Ok([100, 100]));
        assert!(measure(155, 160, true, square).is_err());
        assert!(measure(155, 160, false, circle).is_err());
        assert!(measure(155, 160, false, stretched).is_err());
        assert!(measure(155, 160, false, |_, _| false).is_err());
    }
}
