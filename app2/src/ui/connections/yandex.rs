use std::sync::atomic::AtomicBool;

use crate::{
    providers::{Credentials, ProviderId},
    storage::{Account, Store},
};

#[cfg(all(test, windows))]
mod tests;

pub(in crate::ui) fn access(
    store: &Store,
    profile: &str,
    expected: Option<&Account>,
) -> Result<(Account, Credentials), String> {
    let account = current(store, profile, expected)?;
    let credentials = store
        .credentials(&account)
        .map_err(|error| error.to_string())?
        .ok_or("Подключите Яндекс Музыку заново.")?;
    Ok((account, credentials))
}

pub(in crate::ui) fn current(
    store: &Store,
    profile: &str,
    expected: Option<&Account>,
) -> Result<Account, String> {
    let account = store
        .account(ProviderId::YandexMusic, profile)
        .map_err(|error| error.to_string())?
        .filter(|account| expected.is_none_or(|expected| account.same_binding(expected)))
        .ok_or("Подключение Яндекс Музыки изменилось.")?;
    if store
        .account_revoked(&account)
        .map_err(|error| error.to_string())?
    {
        return Err("Доступ к Яндекс Музыке отозван. Подключите аккаунт заново.".into());
    }
    Ok(account)
}

pub(in crate::ui) fn write<T>(
    expected: &Account,
    operation: impl FnOnce(&Account, &Credentials, &AtomicBool) -> Result<T, String>,
) -> Result<T, String> {
    let store = Store::open_default().map_err(|error| error.to_string())?;
    let cancelled = AtomicBool::new(false);
    let _lock = store
        .lock_connection(ProviderId::YandexMusic, &cancelled)
        .map_err(|error| error.to_string())?
        .ok_or("Подключение занято. Повторите действие.")?;
    let (account, credentials) = access(&store, &expected.profile.id, Some(expected))?;
    operation(&account, &credentials, &cancelled)
}
