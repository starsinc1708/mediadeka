use serde_json::Value;

use super::Entity;
use crate::model::{PublicLink, parse_https};

pub(super) fn exact_link(entity: Entity, row: &Value) -> Option<PublicLink> {
    let (kind, rel_id) = match entity {
        Entity::Artist => ("artist", "04a5b104-a4c2-4bac-99a1-7b837c37d9e4"),
        Entity::Group => ("master", "99e550f3-5ab4-3110-b5b9-fe01d970b126"),
        Entity::Release => ("release", "4a78823c-1c53-4176-a5f3-58026c76f2bc"),
        Entity::Recording => return None,
    };
    let mut same = None;
    for relation in row["relations"].as_array()? {
        if relation["target-type"] != "url"
            || relation["type-id"] != rel_id
            || relation["ended"] != false
        {
            continue;
        }
        let url = parse_https(relation["url"]["resource"].as_str()?, None)?;
        if !matches!(url.host_str(), Some("www.discogs.com" | "discogs.com"))
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return None;
        }
        let (namespace, id) = url.path().strip_prefix('/')?.split_once('/')?;
        if namespace != kind || id.is_empty() || id.contains('/') {
            return None;
        }
        let id = id.split('-').next()?;
        let number = id.parse::<u64>().ok()?;
        if number == 0 || number.to_string() != id || same.is_some_and(|other| other != number) {
            return None;
        }
        same = Some(number);
    }
    let id = same?;
    Some(PublicLink {
        platform: "discogs".to_owned(),
        kind: entity.kind(),
        id: format!("{kind}:{id}"),
        url: format!("https://www.discogs.com/{kind}/{id}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn exact_release_relation_is_not_a_master_an_expired_link_or_a_purchase() {
        let rel = json!({"target-type":"url","type-id":"4a78823c-1c53-4176-a5f3-58026c76f2bc",
            "ended":false,"url":{"resource":"https://www.discogs.com/release/123-Album"}});
        assert_eq!(
            exact_link(Entity::Release, &json!({"relations":[rel]}))
                .unwrap()
                .id,
            "release:123"
        );
        assert!(exact_link(Entity::Group, &json!({"relations":[rel]})).is_none());
        for mutation in [
            json!({"ended":true}),
            json!({"type-id":"purchase"}),
            json!({"url":{"resource":"https://discogs.com/master/123"}}),
        ] {
            let mut bad = rel.clone();
            bad.as_object_mut()
                .unwrap()
                .extend(mutation.as_object().unwrap().clone());
            assert!(exact_link(Entity::Release, &json!({"relations":[bad]})).is_none());
        }
        let mut other = rel.clone();
        other["url"]["resource"] = json!("https://www.discogs.com/release/124");
        assert!(exact_link(Entity::Release, &json!({"relations":[rel,other]})).is_none());
    }
}
