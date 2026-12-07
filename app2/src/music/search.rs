use std::path::PathBuf;

use crate::{model::ObjectKind, storage::Account};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SearchScope {
    pub directory: PathBuf,
    pub region: String,
    pub account: Account,
    pub kind: ObjectKind,
}
