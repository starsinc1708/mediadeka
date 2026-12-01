use std::{collections::HashSet, sync::atomic::AtomicBool};

use serde_json::{Value, json};

use crate::providers::youtube::valid_browse_token;

use super::{
    ApiEndpoint, ArtistReleaseMetadata, ErrorKind, HomeItem, ProviderError, ReleaseKind,
    check_cancelled, feed, named, release_label, release_metadata, text,
};

const MAX_RELEASE_PAGES: usize = 20;

enum NextPage {
    Browse,
    Query(String),
    Body(String),
}

pub(super) fn read(
    shelves: &[&Value],
    artist_id: &str,
    cancelled: &AtomicBool,
    mut browse: impl FnMut(ApiEndpoint<'_>, Value) -> Result<Value, ProviderError>,
) -> Result<Vec<(HomeItem, ArtistReleaseMetadata)>, ProviderError> {
    let mut releases = Vec::new();
    let mut seen_releases = HashSet::new();
    let mut remaining = MAX_RELEASE_PAGES;
    for &shelf in shelves {
        check_cancelled(cancelled)?;
        let header = &shelf["header"]["musicCarouselShelfBasicHeaderRenderer"];
        let label = text(&header["title"]);
        let kind = label.as_deref().and_then(release_label);
        let rows = page_rows([shelf]);
        append(
            &mut releases,
            &mut seen_releases,
            rows.iter().copied(),
            kind,
        );
        if kind.is_none() && !matches!(label.as_deref(), Some("Singles & EPs" | "Синглы и EP"))
        {
            continue;
        }
        let more = more(header);
        let mut next = if more.is_some() {
            Some(NextPage::Browse)
        } else {
            cursor([shelf], &rows)
        };
        let body = more.unwrap_or_else(|| json!({"browseId": artist_id}));
        let mut seen_tokens = HashSet::new();
        while let Some(page) = next.take().filter(|_| remaining > 0) {
            check_cancelled(cancelled)?;
            let request = match &page {
                NextPage::Browse => (ApiEndpoint::Method("browse"), body.clone()),
                NextPage::Query(token) if seen_tokens.insert(token.clone()) => {
                    (ApiEndpoint::BrowseContinuation(token), body.clone())
                }
                NextPage::Body(token) if seen_tokens.insert(token.clone()) => {
                    (ApiEndpoint::Method("browse"), json!({"continuation":token}))
                }
                _ => break,
            };
            remaining -= 1;
            let answer = browse(request.0, request.1);
            check_cancelled(cancelled)?;
            let answer = match answer {
                Ok(answer) => answer,
                Err(error) if error.kind == ErrorKind::Cancelled => return Err(error),
                Err(_) => break,
            };
            let mut containers = Vec::new();
            for renderer in [
                "gridRenderer",
                "gridContinuation",
                "musicCarouselShelfRenderer",
                "musicCarouselShelfContinuation",
                "appendContinuationItemsAction",
            ] {
                named(&answer, renderer, &mut containers);
            }
            let rows = page_rows(containers.iter().copied());
            append(
                &mut releases,
                &mut seen_releases,
                rows.iter().copied(),
                kind,
            );
            next = cursor(containers, &rows);
        }
    }
    Ok(releases)
}

fn more(header: &Value) -> Option<Value> {
    [
        &header["title"]["runs"][0],
        &header["moreContentButton"]["buttonRenderer"],
    ]
    .into_iter()
    .find_map(|link| {
        let endpoint = &link["navigationEndpoint"]["browseEndpoint"];
        let id = endpoint["browseId"]
            .as_str()
            .filter(|id| id.starts_with("UC") && feed::safe_id(id))?;
        let params = endpoint["params"]
            .as_str()
            .filter(|params| valid_browse_token(params))?;
        Some(json!({"browseId": id, "params": params}))
    })
}

fn page_rows<'a>(containers: impl IntoIterator<Item = &'a Value>) -> Vec<&'a Value> {
    containers
        .into_iter()
        .flat_map(|container| {
            container["items"]
                .as_array()
                .or_else(|| container["contents"].as_array())
                .or_else(|| container["continuationItems"].as_array())
                .into_iter()
                .flatten()
        })
        .collect()
}

fn cursor<'a>(
    containers: impl IntoIterator<Item = &'a Value>,
    rows: &[&'a Value],
) -> Option<NextPage> {
    containers
        .into_iter()
        .flat_map(|container| container["continuations"].as_array().into_iter().flatten())
        .filter_map(|entry| entry["nextContinuationData"]["continuation"].as_str())
        .find(|token| valid_browse_token(token))
        .map(|token| NextPage::Query(token.to_owned()))
        .or_else(|| {
            rows.iter()
                .filter_map(|row| {
                    let endpoint = &row["continuationItemRenderer"]["continuationEndpoint"];
                    endpoint["continuationCommand"]["token"]
                        .as_str()
                        .or_else(|| {
                            endpoint["commandExecutorCommand"]["commands"]
                                .as_array()?
                                .iter()
                                .map(|command| &command["continuationCommand"])
                                .filter(|command| {
                                    command["request"] == "CONTINUATION_REQUEST_TYPE_BROWSE"
                                })
                                .find_map(|command| command["token"].as_str())
                        })
                })
                .find(|token| valid_browse_token(token))
                .map(|token| NextPage::Body(token.to_owned()))
        })
}

fn append<'a>(
    releases: &mut Vec<(HomeItem, ArtistReleaseMetadata)>,
    seen: &mut HashSet<String>,
    rows: impl IntoIterator<Item = &'a Value>,
    kind: Option<ReleaseKind>,
) {
    for card in rows
        .into_iter()
        .filter_map(|row| feed::home_item(row, "Релиз"))
        .filter(|card| card.id.starts_with("browse:MPRE") && seen.insert(card.id.clone()))
    {
        let metadata = release_metadata(&card.subtitle, kind);
        releases.push((card, metadata));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: &str, subtitle: &str) -> Value {
        json!({"musicTwoRowItemRenderer": {
            "title":{"simpleText":id},
            "subtitle":{"simpleText":subtitle},
            "navigationEndpoint":{"browseEndpoint":{"browseId":id}}
        }})
    }

    fn shelf(label: &str, rows: Vec<Value>) -> Value {
        json!({
            "contents": rows,
            "header":{"musicCarouselShelfBasicHeaderRenderer":{"title":{"runs":[{
                "text":label,
                "navigationEndpoint":{"browseEndpoint":{"browseId":"UCreleases","params":"a%3D"}}
            }]}}}
        })
    }

    #[test]
    fn follows_the_release_browse_endpoint_and_grid_continuation() {
        let albums = shelf("Альбомы", vec![card("MPREfirst", "2024")]);
        let unrelated = shelf("Related", vec![card("UCanother", "")]);
        let mut calls = 0;
        let releases = read(&[&albums, &unrelated], "UCartist", &AtomicBool::new(false), |endpoint, body| {
            let url = endpoint.url("https://music.youtube.com");
            let expected = ["", "&ctoken=page2%3D&continuation=page2%3D"][calls];
            assert_eq!(url, format!("https://music.youtube.com/youtubei/v1/browse?prettyPrint=false&alt=json{expected}"));
            assert_eq!(body, json!({"browseId":"UCreleases","params":"a%3D"}));
            calls += 1;
            Ok(if calls == 1 {
                json!({"contents":{"gridRenderer":{
                    "items":[card("MPREfirst", "2024"), card("MPREsecond", "EP · 2022")],
                    "continuations":[{"nextContinuationData":{"continuation":"page2%3D"}}]
                }}})
            } else {
                json!({"continuationContents":{"gridContinuation":{
                    "items":[card("MPREthird","2020")]
                }}})
            })
        })
        .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(
            releases
                .iter()
                .map(|(card, item)| (card.id.as_str(), item.kind, item.date.as_deref()))
                .collect::<Vec<_>>(),
            [
                ("browse:MPREfirst", Some(ReleaseKind::Album), Some("2024")),
                ("browse:MPREsecond", Some(ReleaseKind::Ep), Some("2022")),
                ("browse:MPREthird", Some(ReleaseKind::Album), Some("2020")),
            ]
        );
    }

    #[test]
    fn follows_direct_carousel_tokens_only_once() {
        let shelf = json!({
            "header":{"musicCarouselShelfBasicHeaderRenderer":{"title":{"simpleText":"Singles"}}},
            "contents":[card("MPREfirst", "2024"), {"continuationItemRenderer":{
                "continuationEndpoint":{"commandExecutorCommand":{"commands":[{
                    "continuationCommand":{"request":"CONTINUATION_REQUEST_TYPE_BROWSE","token":"more"}
                }]}}
            }}]
        });
        let mut calls = 0;
        let releases = read(
            &[&shelf],
            "UCartist",
            &AtomicBool::new(false),
            |endpoint, body| {
                assert!(matches!(endpoint, ApiEndpoint::Method("browse")));
                assert_eq!(body, json!({"continuation":"more"}));
                calls += 1;
                Ok(
                    json!({"onResponseReceivedActions":[{"appendContinuationItemsAction":{
                        "continuationItems":[card("MPREsecond", ""), {"continuationItemRenderer":{
                            "continuationEndpoint":{"continuationCommand":{"token":"more"}}
                        }}]
                    }}]}),
                )
            },
        )
        .unwrap();
        assert_eq!(calls, 1);
        assert_eq!(releases.len(), 2);
        assert_eq!(releases[1].1.kind, Some(ReleaseKind::Single));
    }

    #[test]
    fn keeps_the_artist_preview_after_optional_failure_and_stops_on_cancellation() {
        let album = shelf("Альбомы", vec![card("MPREfirst", "2024")]);
        let singles = shelf("Синглы", vec![card("MPREsecond", "2022")]);
        let cancelled = AtomicBool::new(false);
        let mut requests = 0;
        let releases = read(&[&album, &singles], "UCartist", &cancelled, |_, _| {
            requests += 1;
            if requests == 1 {
                return Err(ProviderError::new(
                    ErrorKind::Rejected,
                    "optional shelf rejected",
                ));
            }
            Ok(json!({"contents":{"gridRenderer":{"items":[card("MPREthird","2020")]}}}))
        })
        .unwrap();
        assert_eq!(requests, 2);
        assert_eq!(
            releases
                .iter()
                .map(|(card, _)| card.id.as_str())
                .collect::<Vec<_>>(),
            ["browse:MPREfirst", "browse:MPREsecond", "browse:MPREthird"]
        );
        let error = read(&[&album], "UCartist", &cancelled, |_, _| {
            cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
            Err(ProviderError::new(
                ErrorKind::Network,
                "optional shelf unavailable",
            ))
        })
        .err()
        .unwrap();
        assert_eq!(error.kind, ErrorKind::Cancelled);
    }
}
