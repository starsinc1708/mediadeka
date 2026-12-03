use std::time::Duration;

use librespot_core::Session;
use librespot_protocol::{
    entity_extension_data::EntityExtensionData,
    extended_metadata::{BatchedEntityRequest, EntityRequest, ExtensionQuery},
    extension_kind::ExtensionKind,
};
use protobuf::EnumOrUnknown;
use tokio::time::timeout;

use crate::providers::{ErrorKind, ProviderError};

const BATCH_TIMEOUT: Duration = Duration::from_secs(15);

pub(super) async fn read_batch<'a>(
    session: &Session,
    uris: impl IntoIterator<Item = &'a str>,
    kind: ExtensionKind,
) -> Result<impl Iterator<Item = EntityExtensionData>, ProviderError> {
    let entity_request = uris
        .into_iter()
        .map(|uri| EntityRequest {
            entity_uri: uri.to_owned(),
            query: vec![ExtensionQuery {
                extension_kind: EnumOrUnknown::new(kind),
                ..Default::default()
            }],
            ..Default::default()
        })
        .collect();
    let result = timeout(
        BATCH_TIMEOUT,
        session
            .spclient()
            .get_extended_metadata(BatchedEntityRequest {
                entity_request,
                ..Default::default()
            }),
    )
    .await
    .map_err(|_| {
        ProviderError::new(
            ErrorKind::Network,
            crate::tr!("provider.spotify.metadata-timeout"),
        )
    })?
    .map_err(|error| {
        super::service_error(
            error,
            super::ServiceFailure {
                unavailable: crate::tr!("provider.spotify.metadata-unavailable"),
                limited: crate::tr!("provider.spotify.metadata-rate-limited"),
                other: crate::tr!("provider.spotify.metadata-read-error"),
            },
        )
    })?;
    Ok(result
        .extended_metadata
        .into_iter()
        .flat_map(|entry| entry.extension_data))
}
