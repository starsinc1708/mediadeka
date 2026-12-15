use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use gpui::{AppContext as _, Context, Entity, Task};
use guise::{Size, TextInput};

use crate::{
    acquisition::{
        self, NetworkCatalogEndpoint, NetworkSearchFailure, NetworkSearchHit, NetworkSearchResults,
        TorrentSearchHit, TorznabResults,
    },
    runtime,
    ui::MainView,
};

use super::{Tone, profile};

pub(super) enum NetworkState {
    Pending,
    Ready(NetworkSearchResults, TorznabResults),
    Cancelled,
    Failed(String),
}

pub(super) struct NetworkUi {
    pub(super) input: Entity<TextInput>,
    pub(super) peer: Entity<TextInput>,
    pub(super) index_input: Entity<TextInput>,
    pub(super) indexes: Option<Vec<NetworkCatalogEndpoint>>,
    pub(super) endpoints: Option<Vec<NetworkCatalogEndpoint>>,
    pub(super) state: Option<NetworkState>,
    pub(super) claim: Option<NetworkSearchHit>,
    pub(super) confirmed: bool,
    pub(super) approving: bool,
    pub(super) configuring: bool,
    pub(super) status: Option<(String, Tone)>,
    pub(super) page: usize,
    pub(super) index_page: usize,
    task: Option<Task<()>>,
    config: Option<Task<()>>,
    stop: Option<Arc<AtomicBool>>,
    generation: u64,
}

impl NetworkUi {
    pub(super) fn new(cx: &mut Context<MainView>) -> Self {
        let input = cx.new(|cx| {
            TextInput::new(cx)
                .id("acq-network-endpoint")
                .label(crate::tr!("acq.network-url"))
                .accessible_name(crate::tr!("acq.network-url"))
                .max_length(2048)
                .size(Size::Sm)
                .tab_order(800)
        });
        let peer = cx.new(|cx| {
            TextInput::new(cx)
                .id("acq-network-peer")
                .label(crate::tr!("acq.network-peer"))
                .accessible_name(crate::tr!("acq.network-peer"))
                .max_length(64)
                .size(Size::Sm)
                .tab_order(829)
        });
        let index_input = cx.new(|cx| {
            TextInput::new(cx)
                .id("acq-search-index-url")
                .label(crate::tr!("acq.search-index-url"))
                .accessible_name(crate::tr!("acq.search-index-url"))
                .max_length(2048)
                .size(Size::Sm)
                .tab_order(840)
        });
        Self {
            input,
            index_input,
            indexes: None,
            peer,
            endpoints: None,
            state: None,
            claim: None,
            confirmed: false,
            approving: false,
            configuring: false,
            status: None,
            page: 0,
            index_page: 0,
            task: None,
            config: None,
            stop: None,
            generation: 0,
        }
    }

    pub(super) fn cancel(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop.store(true, Ordering::Release);
        }
        self.generation = self.generation.wrapping_add(1);
        self.task = None;
        self.page = 0;
        self.index_page = 0;
        self.approving = false;
        self.claim = None;
        self.confirmed = false;
        self.status = None;
    }

    fn begin(&mut self) -> (u64, Arc<AtomicBool>) {
        self.cancel();
        let stop = Arc::new(AtomicBool::new(false));
        self.stop = Some(stop.clone());
        (self.generation, stop)
    }

    fn finish(&mut self, generation: u64) -> bool {
        if self.generation != generation {
            return false;
        }
        self.task = None;
        self.stop = None;
        self.approving = false;
        true
    }
}

impl Drop for NetworkUi {
    fn drop(&mut self) {
        if let Some(stop) = &self.stop {
            stop.store(true, Ordering::Release);
        }
    }
}

fn connected_search_sources()
-> Result<(Vec<NetworkCatalogEndpoint>, Vec<NetworkCatalogEndpoint>), String> {
    let dir = profile()?;
    Ok((
        acquisition::list_network_catalogs(&dir)?,
        acquisition::list_torznab_indexes(&dir)?,
    ))
}

fn independently_confirmed_peer(value: &str) -> Option<SocketAddr> {
    let peer = value.trim().parse::<SocketAddr>().ok()?;
    (peer.ip().is_loopback() && peer.port() != 0).then_some(peer)
}

impl MainView {
    pub(super) fn ensure_network_catalog_endpoints(&mut self, cx: &mut Context<Self>) {
        let network = &mut self.acquisition.network;
        if network.endpoints.is_some() || network.config.is_some() {
            return;
        }
        network.config = Some(cx.spawn(async move |view, cx| {
            let result = runtime::disk().spawn(connected_search_sources).await;
            let _ = view.update(cx, |view, cx| {
                let network = &mut view.acquisition.network;
                network.config = None;
                match result {
                    Ok((endpoints, indexes)) => {
                        network.endpoints = Some(endpoints);
                        network.indexes = Some(indexes);
                        view.start_network_catalog_search(cx);
                    }
                    Err(error) => {
                        network.status = Some((error, Tone::Error));
                        cx.notify();
                    }
                }
            });
        }));
    }

    pub(super) fn configure_network_catalog(
        &mut self,
        index: bool,
        remove: Option<NetworkCatalogEndpoint>,
        cx: &mut Context<Self>,
    ) {
        let network = &mut self.acquisition.network;
        if network.config.is_some() {
            return;
        }
        let input = if index {
            &network.index_input
        } else {
            &network.input
        };
        let raw = input.read(cx).text();
        if remove.is_none() && raw.trim().is_empty() {
            network.status = Some((crate::tr!("acq.network-url-empty").into(), Tone::Error));
            cx.notify();
            return;
        }
        network.cancel();
        network.state = None;
        network.configuring = true;
        network.config = Some(cx.spawn(async move |view, cx| {
            let result = runtime::disk()
                .spawn(move || {
                    let profile = profile()?;
                    match (index, remove) {
                        (true, Some(endpoint)) => {
                            acquisition::remove_torznab_index(&profile, &endpoint)?
                        }
                        (false, Some(endpoint)) => {
                            acquisition::remove_network_catalog(&profile, &endpoint)?
                        }
                        (true, None) => {
                            acquisition::save_torznab_index(&profile, raw.trim())?;
                        }
                        (false, None) => {
                            acquisition::save_network_catalog(&profile, raw.trim())?;
                        }
                    }
                    connected_search_sources()
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let network = &mut view.acquisition.network;
                network.config = None;
                network.configuring = false;
                match result {
                    Ok((endpoints, indexes)) => {
                        network.endpoints = Some(endpoints);
                        network.indexes = Some(indexes);
                        let input = if index {
                            &network.index_input
                        } else {
                            &network.input
                        };
                        input.update(cx, |input, cx| input.set_text("", cx));
                        view.start_network_catalog_search(cx);
                    }
                    Err(error) => {
                        network.status = Some((error, Tone::Error));
                        cx.notify();
                    }
                }
            });
        }));
        cx.notify();
    }

    pub(super) fn start_network_catalog_search(&mut self, cx: &mut Context<Self>) {
        let pane = &mut self.acquisition;
        let network = &mut pane.network;
        let Some(query) = pane.request.as_ref().map(|request| request.query()) else {
            cx.notify();
            return;
        };
        let (Some(endpoints), Some(indexes)) = (network.endpoints.clone(), network.indexes.clone())
        else {
            self.ensure_network_catalog_endpoints(cx);
            return;
        };
        network.peer.update(cx, |input, cx| input.set_text("", cx));
        if (endpoints.is_empty() && indexes.is_empty()) || network.configuring {
            network.cancel();
            network.state = None;
            cx.notify();
            return;
        }
        let (generation, stop) = network.begin();
        network.state = Some(NetworkState::Pending);
        network.task = Some(cx.spawn(async move |view, cx| {
            let result = runtime::network()
                .spawn(move || {
                    let mut catalogs = if endpoints.is_empty() {
                        NetworkSearchResults::default()
                    } else {
                        acquisition::search_network_catalogs(&query, &endpoints, &stop)?
                    };
                    let indexed = if indexes.is_empty() {
                        TorznabResults::default()
                    } else {
                        match profile().and_then(|dir| {
                            acquisition::search_torznab_indexes(&dir, &query, &indexes, &stop)
                        }) {
                            Ok(indexed) => indexed,
                            Err(reason) => {
                                catalogs.failures.extend(indexes.iter().map(|endpoint| {
                                    NetworkSearchFailure {
                                        endpoint: endpoint.as_str().to_owned(),
                                        reason: reason.clone(),
                                    }
                                }));
                                TorznabResults::default()
                            }
                        }
                    };
                    Ok::<_, String>((catalogs, indexed))
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let network = &mut view.acquisition.network;
                if network.finish(generation) {
                    network.state = Some(match result {
                        Ok((catalogs, indexes)) => NetworkState::Ready(catalogs, indexes),
                        Err(error) => NetworkState::Failed(error),
                    });
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub(super) fn stop_network_catalog_search(&mut self, cx: &mut Context<Self>) {
        let network = &mut self.acquisition.network;
        if network.approving {
            return;
        }
        network.cancel();
        network.state = Some(NetworkState::Cancelled);
        cx.notify();
    }

    pub(super) fn stage_network_claim(
        &mut self,
        generation: u64,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let pane = &mut self.acquisition;
        if pane.task.is_some() || pane.network.approving || pane.network.generation != generation {
            return;
        }
        let Some(NetworkState::Ready(results, _)) = pane.network.state.as_ref() else {
            return;
        };
        let Some(hit) = results.hits.get(index).cloned() else {
            return;
        };
        pane.clear_preview();
        pane.network.claim = Some(hit);
        pane.network.confirmed = false;
        pane.network
            .peer
            .update(cx, |input, cx| input.set_text("", cx));
        pane.network.status = None;
        pane.selection_jump = true;
        self.open_advanced_settings(crate::ui::settings::Section::Downloads, cx);
    }

    pub(super) fn approve_network_claim(&mut self, cx: &mut Context<Self>) {
        let pane = &mut self.acquisition;
        if pane.task.is_some() || pane.network.approving || !pane.network.confirmed {
            return;
        }
        let network = &mut pane.network;
        let Some(hit) = network.claim.clone() else {
            return;
        };
        let endpoint = network.endpoints.as_ref().and_then(|list| {
            list.iter()
                .find(|endpoint| endpoint.as_str() == hit.endpoint)
        });
        let Some(endpoint) = endpoint.cloned() else {
            network.status = Some((crate::tr!("acq.network-stale").into(), Tone::Error));
            cx.notify();
            return;
        };
        let Some(peer) = independently_confirmed_peer(&network.peer.read(cx).text()) else {
            network.status = Some((crate::tr!("acq.network-peer-invalid").into(), Tone::Error));
            cx.notify();
            return;
        };
        let (page, index_page) = (network.page, network.index_page);
        let (generation, stop) = network.begin();
        network.page = page;
        network.index_page = index_page;
        network.claim = Some(hit.clone());
        network.approving = true;
        let epoch = pane.search_epoch;
        network.task = Some(cx.spawn(async move |view, cx| {
            let result = runtime::network()
                .spawn(move || {
                    let profile = profile()?;
                    let saved = acquisition::approve_network_catalog_hit(
                        &profile, &endpoint, &hit, peer, true, &stop,
                    )?;
                    let hit = Arc::new(TorrentSearchHit {
                        direct_recording: None,
                        catalog_pin: saved.pin,
                        source_id: hit.source_id,
                        title: hit.title,
                        artist: hit.artist,
                        authority: hit.authority,
                        album: hit.album,
                        track: hit.track,
                        year: hit.year,
                        edition: hit.edition,
                        file_indices: hit.file_indices,
                        size_bytes: hit.size_bytes,
                        declared_formats: hit.declared_formats,
                    });
                    let picker = acquisition::release_picker(&profile, &hit)?;
                    Ok::<_, String>((picker, hit))
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let pane = &mut view.acquisition;
                if pane.network.finish(generation) && pane.search_epoch == epoch {
                    match result {
                        Ok((picker, hit)) => {
                            if pane.show_search_picker(picker, hit) {
                                pane.search_memo = None;
                                pane.network.claim = None;
                                pane.network
                                    .peer
                                    .update(cx, |input, cx| input.set_text("", cx));
                                view.refresh_acquisition_catalogs(cx);
                            } else {
                                pane.network.status =
                                    Some((crate::tr!("acq.network-stale").into(), Tone::Error));
                            }
                        }
                        Err(error) => pane.network.status = Some((error, Tone::Error)),
                    }
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub(super) fn choose_index_result(
        &mut self,
        generation: u64,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let network = &self.acquisition.network;
        if network.generation != generation || network.configuring || network.approving {
            return;
        }
        let Some(NetworkState::Ready(_, results)) = &network.state else {
            return;
        };
        let Some(hit) = results.hits.get(index) else {
            return;
        };
        self.open_authorized_search_hit(Arc::new(hit.authorized.clone()), cx);
    }

    pub(super) fn change_network_results_page(&mut self, next: bool, cx: &mut Context<Self>) {
        let network = &mut self.acquisition.network;
        if let Some(NetworkState::Ready(results, _)) = &network.state {
            let last = results.hits.len().saturating_sub(1) / super::PAGE;
            network.page = if next {
                (network.page + 1).min(last)
            } else {
                network.page.saturating_sub(1)
            };
            cx.notify();
        }
    }

    pub(super) fn change_index_results_page(&mut self, next: bool, cx: &mut Context<Self>) {
        let network = &mut self.acquisition.network;
        if let Some(NetworkState::Ready(_, results)) = &network.state {
            let last = results.hits.len().saturating_sub(1) / super::PAGE;
            network.index_page = if next {
                (network.index_page + 1).min(last)
            } else {
                network.index_page.saturating_sub(1)
            };
            cx.notify();
        }
    }

    pub(super) fn network_generation(&self) -> u64 {
        self.acquisition.network.generation
    }
}

#[cfg(test)]
mod tests {
    use super::independently_confirmed_peer;

    #[test]
    fn network_claim_cannot_supply_a_public_or_implicit_peer() {
        assert!(independently_confirmed_peer("127.0.0.1:7777").is_some());
        assert!(independently_confirmed_peer("[::1]:7777").is_some());
        assert!(independently_confirmed_peer("").is_none());
        assert!(independently_confirmed_peer("127.0.0.1:0").is_none());
        assert!(independently_confirmed_peer("192.0.2.1:7777").is_none());
        assert!(independently_confirmed_peer("localhost:7777").is_none());
    }
}
