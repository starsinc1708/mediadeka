import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

def grab(file, before, after):
    s = (ROOT / 'app2/src' / file).read_text()
    return s[s.index(before):s.index(after,s.index(before))].strip() + '\n'
def norm(s):
    return re.sub(r'pub\(in crate::[^)]*\) ', '', s).replace('crate::providers::ProviderId','ProviderId').replace('crate::music::library::Scope','Scope').replace('crate::storage::SpaceKind','SpaceKind').replace('crate::state::ActiveSession','ActiveSession').replace('crate::ui::workspace::Page','Page').replace('use Scope;','').replace('pub(super) ', '')
method_specs = [
    ('ui/workspace/navigation/space_switcher.rs','    fn apply_sidebar_space(', '\n}\n\n#[cfg(test)]'),
    ('ui/home/sources.rs','    pub(in crate::ui) fn set_sidebar_home_source(', '    fn home_mode_switch_visible('),
    ('ui/music/search.rs','    pub(in crate::ui) fn catalog_search_session(', '    pub(in crate::ui) fn catalog_search_origin('),
    ('ui/music/search.rs','    fn connected_search_sources(', '    pub(in crate::ui) fn catalog_search_location('),
    ('ui/music/search.rs','    pub(in crate::ui) fn retarget_catalog_search(', '    pub(in crate::ui) fn global_search_pending('),
    ('ui/workspace/startup.rs','    pub(in crate::ui) fn space_key_connected(', '    pub(in crate::ui) fn capture_space_view('),
]
start_specs = [
    ('ui/workspace/navigation/space_switcher.rs','#[derive(Clone, Eq, PartialEq)]\nenum Choice', '\nimpl MainView'),
    ('ui/workspace/routes.rs','#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]\npub(in crate::ui) struct SpaceKey', '\n#[derive(Clone, Debug, Default'),
    ('music/library/index.rs','#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]\npub(crate) enum Scope', '    pub(crate) fn label('),
    ('music/library.rs','#[derive(Clone, Debug, Eq, PartialEq)]\npub(crate) enum SearchSources', '#[cfg(test)]'),
    ('ui/home.rs','#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]\npub(super) enum HomeSpace', '\nimpl HomeSpace'),
    ('ui/home/feeds.rs','#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]\npub(in crate::ui) struct FeedSource', '\nimpl FeedSource'),
    ('ui/music.rs','struct Request {', 'fn run_job<'),
]
data=''
for file,before,after in start_specs:
    data+=norm(grab(file,before,after))
    if file=='music/library/index.rs': data+='}\n'
data+='impl MainView {\n'+''.join(norm(grab(*x)) for x in method_specs)+'\n}\n'
data+='impl HomeUi {\n'+norm(grab('ui/home.rs','    pub(in crate::ui) fn catalog_search_sources(', '    pub(in crate::ui) fn is_saving('))+'}\n'
queue=grab('playback/queue.rs','use super::queue_resume','\nimpl Queue {')
queue+='impl Queue {\n'+grab('playback/queue.rs','    pub(super) fn resume_plan(', '    pub(super) fn replace(')
queue+=grab('playback/queue.rs','    fn entry(&mut self, data:', '    pub(super) fn at(')
queue+=grab('playback/queue.rs','    pub(super) fn entries(', '    pub(super) fn upcoming(')+'}\n'
qresume=grab('playback/queue_resume.rs','use std::sync::','\nimpl QueueResume {')
qresume=qresume.replace('use serde::{Deserialize, Serialize};','').replace(', Serialize, Deserialize','').replace('    #[serde(skip)]\n','')
qresume+='impl Playback {\n'+grab('playback/queue_resume.rs','    pub(crate) fn restore_queue(', '    pub(super) fn play_current_or_resume(')+'}\n'
proxy='''
mod playback {
    use super::{Scope, Arc};
    #[derive(Clone, Debug)] struct Track { id: &'static str, duration: Option<u32> }
    #[derive(Clone, Debug)] struct QueueEntry { source: Scope, track: Track }
    #[derive(Clone, Copy, PartialEq, Eq, Debug)] enum Repeat { All }
    enum Status { Idle, Loading, Failed(()), Playing }
    struct Frame { position: f64, status: Status, completed: bool }
    struct Room { personal_position: Option<f64>, entry: Option<QueueEntry> }
    struct Playback { queue: queue::Queue, repeat: Repeat, frame: Frame, resume_position: Option<f64>, shared_room: Option<Room> }
    mod queue {
''' + queue + '''
}
mod queue_resume {
''' + qresume + '''
    }
    use queue_resume::{QueueResume,QueueResumePlan,QueueResumeProgress,ResumeEntry};
    impl Playback {
''' + grab('playback.rs','    pub(crate) fn current(&self)', '    pub(crate) fn upcoming(')+grab('playback.rs','    pub(crate) fn current_index(', '    pub(crate) fn generation(')+grab('playback.rs','    pub(crate) fn position(&self)', '    pub(crate) fn duration(')+'''
    }
    pub struct Fixed { playback: Playback, saved: Arc<QueueResumePlan> }
    impl Fixed {
        pub fn new(owners: [Scope; 3]) -> Self {
            let mut playback = Playback {
                queue: Default::default(), repeat: Repeat::All,
                frame: Frame { position: 0., status: Status::Idle, completed: false },
                resume_position: None, shared_room: None,
            };
            let entries = owners.into_iter().zip(["local", "now", "next"]).map(|(source,id)|
                ResumeEntry { entry: QueueEntry { source, track: Track { id, duration: Some(90) } }, autoplay: false }
            ).collect();
            playback.restore_queue(QueueResume {
                plan: QueueResumePlan::new(entries, vec![2,1,0], false, 0, 0),
                progress: QueueResumeProgress { current: Some(1), position_ms: 42500, repeat: Repeat::All },
            });
            let saved = playback.queue_resume_update(None).unwrap().plan;
            Self { playback, saved }
        }
        pub fn unchanged(&self, owners: &[Scope; 3]) {
            let saved = self.playback.queue_resume_update(Some(&self.saved)).unwrap();
            assert!(Arc::ptr_eq(&saved.plan,&self.saved));
            assert_eq!(saved.plan.order, [2,1,0]);
            assert_eq!(self.playback.queue_revision(), 1);
            assert_eq!(saved.progress.current, Some(1));
            assert_eq!(saved.progress.position_ms,42500);
            assert_eq!(saved.progress.repeat,Repeat::All);
            assert_eq!(self.playback.current().unwrap().track.id,"now");
            let actual: Vec<_> = self.playback.entries().map(|e| (e.track.id,&e.source)).collect();
            assert_eq!(actual, [("next", &owners[2]), ("now", &owners[1]), ("local", &owners[0])]);
        }
    }
}
'''
body=r'''
use std::{marker::PhantomData,sync::{Arc,atomic::{AtomicBool, Ordering}}};
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
enum ProviderId { Spotify, YandexMusic }
impl ProviderId {
    const ALL: [Self; 2] = [Self::Spotify, Self::YandexMusic];
    fn as_str(self) -> &'static str { match self { Self::Spotify => "spotify", Self::YandexMusic => "yandex-music" } }
}
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)] enum SpaceKind { All, Local, Profile }
#[derive(Clone,Copy,PartialEq)] enum Page { Home, History, Search }
impl Page { fn library_tab(self) -> Option<()> { None } }
#[derive(Clone,Copy)] enum ObjectKind { Track }
#[derive(Clone)] enum Route { Search { kind: ObjectKind, query: String }, Other }
#[derive(Clone,Default)] struct SearchLocation { session: SearchSession, independent_scope: bool, sources: Option<SearchSources> }
#[derive(Clone)] enum PageState { Search(SearchLocation), Other }
type SearchSession = Option<(ProviderId, String)>;
struct Routes { current: Route, state: PageState }
impl Routes {
    fn current(&self) -> &Route { &self.current }
    fn state(&self) -> &PageState { &self.state }
    fn remember(&mut self,s: PageState) { self.state=s; }
}
struct Profile { id: String }
struct Account { profile: Profile, provider: ProviderId }
enum ActiveSession { Guest, Account { provider: ProviderId, profile: Profile } }
struct HomeView { accounts: Vec<Account>, session: ActiveSession }
struct State(HomeView);
impl State { fn home_view(&self) -> Option<(&HomeView, ())> { Some((&self.0,())) } }
struct HomeUi { space: HomeSpace }
struct Context<T>(PhantomData<T>);
impl<T> Context<T> { fn notify(&mut self) {} }
struct Window;
struct Startup { last_space_selection: Option<SpaceKey>, pending_space_selection: Option<SpaceKey> }
struct Workspace { routes: Routes, startup: Startup }
struct SearchInput;
enum Input { Url(()), Text }
impl SearchInput { fn new(_:ObjectKind,_:&str)->Option<Input>{Some(Input::Text)} }
impl Input { }
struct Search { cleared: usize }
impl Search { fn clear_results(&mut self) { self.cleared+=1; } }
struct Select;
impl Select { fn focus_trigger(&self, _: &mut Window, _: &mut Context<MainView>) {} }
struct Task<T>(PhantomData<T>);
struct Music { catalog_address: Option<String>, request: Option<Request>, search: Search, library_source_select: Select }
struct MainView { state: State, home: HomeUi, workspace: Workspace, music: Music,
    jobs: Vec<(String,SearchSources,bool)>, player: playback::Fixed }
impl MainView {
    fn can_interact_with_space_switcher(&self)->bool { true }
    fn music_page(&self)->Page { Page::Search }
    fn select_home_space(&mut self,_: HomeSpace,_:&mut Context<Self>) { unreachable!() }
    fn sidebar_guest_source(&self,_:&HomeView)->Option<ProviderId> { unreachable!() }
    fn show_connections_settings(&mut self,_:&mut Window,_:&mut Context<Self>) { unreachable!() }
    fn set_sidebar_library_source(&mut self,_: Option<&Scope>,_:&mut Context<Self>) { unreachable!() }
    fn change_history_space(&mut self,_:Option<Scope>,_:&mut Context<Self>) { unreachable!() }
    fn retarget_search_palette(&mut self,_:&mut Context<Self>) {}
    fn stop_workspace_scrolling(&mut self) {}
    fn cancel_workspace_scroll_restore(&mut self) {}
    fn reset_scroll(&mut self) {}
    fn search_music(&mut self,_: ObjectKind,query:String,_:&mut Context<Self>) {
        let PageState::Search(s)=self.workspace.routes.state() else { unreachable!() };
        self.jobs.push((query,s.sources.clone().unwrap(),s.independent_scope));
        self.music.request=Some(Request { cancelled: Arc::new(AtomicBool::new(false)), _task: Task(PhantomData) });
    }
}
fn main(){
    let source = |provider, profile: &str| Scope::Provider {provider,profile:profile.into()};
    let spotify=source(ProviderId::Spotify,"same-id"); let yandex=source(ProviderId::YandexMusic,"same-id");
    let disconnected=source(ProviderId::Spotify,"not-connected");
    let owners=[Scope::Local,spotify.clone(),yandex.clone()];
    let mut view=MainView {
        state: State(HomeView { accounts: [ProviderId::Spotify,ProviderId::YandexMusic].into_iter().map(|provider|
                Account {provider,profile:Profile{id:"same-id".into()}}).collect(),
            session:ActiveSession::Account{provider:ProviderId::Spotify,profile:Profile{id:"same-id".into()}} }),
        home: HomeUi { space: HomeSpace::All }, workspace: Workspace {
            routes: Routes { current: Route::Search{kind:ObjectKind::Track, query:"unchanged query".into()}, state:PageState::Other },
            startup: Startup{last_space_selection:None,pending_space_selection:None} },
        music:Music { catalog_address:None, request:None,search:Search{cleared:0},library_source_select:Select },
        jobs:Vec::new(),player:playback::Fixed::new(owners.clone()),
    };
    let session=view.catalog_search_session();
    let mut cx=Context(PhantomData); let mut win=Window; let mut previous:Option<Arc<AtomicBool>>=None;
    for (count, (selected, expected, public)) in [
        (Some(spotify.clone()), vec![spotify.clone()],false),
        (Some(yandex.clone()), vec![yandex.clone()],false),
        (Some(Scope::Local), vec![Scope::Local],false),
        (None, owners.to_vec(),true),
    ].into_iter().enumerate(){
        let choice=selected.clone().map_or(Choice::All,Choice::Source);
        view.apply_sidebar_space(choice.clone(),&mut win,&mut cx);
        assert_eq!(view.catalog_search_session(),session);
        let key=SpaceKey::from_sources(selected.as_slice());
        assert_eq!(view.workspace.startup.pending_space_selection.as_ref(),Some(&key));
        assert_eq!(key.to_sources(),selected.as_slice());
        assert_eq!(view.jobs.len(),count+1);
        let (query,sources,independent)=view.jobs.last().unwrap();
        assert_eq!(query,"unchanged query");
        assert_eq!(sources,&SearchSources::Only(expected));
        assert!(!sources.contains(&disconnected));
        assert_eq!(*independent,public);
        assert_eq!(view.music.search.cleared,count+1);
        if let Some(flag)=previous.take(){assert!(flag.load(Ordering::Relaxed));}
        let active=Arc::clone(&view.music.request.as_ref().unwrap().cancelled);
        view.apply_sidebar_space(choice,&mut win,&mut cx);
        assert_eq!(view.jobs.len(),count+1);
        assert!(!active.load(Ordering::Relaxed));
        previous=Some(active);
        view.player.unchanged(&owners);
    }
    let active=previous.unwrap();
    assert_eq!(view.jobs.iter().map(|(_, scope, _)| scope).filter(|scope| scope.includes_remote()).count(), 3);
    view.apply_sidebar_space(Choice::Source(disconnected),&mut win,&mut cx);
    assert_eq!(view.jobs.len(),4);
    assert_eq!(view.workspace.startup.last_space_selection,Some(SpaceKey::all()));
    assert!(!active.load(Ordering::Relaxed));
    assert_eq!(view.catalog_search_session(),session);
    view.player.unchanged(&owners);
    println!("4 source changes + repeated choices + disconnected rejection: scoped search/request flags and queue unchanged");
}
'''
body=body.replace('struct SearchInput;\nenum Input { Url(()), Text }\nimpl SearchInput { fn new(_:ObjectKind,_:&str)->Option<Input>{Some(Input::Text)} }\nimpl Input { }','enum SearchInput { Url(()), Text }\nimpl SearchInput { fn new(_:ObjectKind,_:&str)->Option<Self>{Some(Self::Text)} }')
with tempfile.TemporaryDirectory(prefix='md112-') as tmp:
    p=Path(tmp)
    source = body + data + proxy
    source = re.sub(r'^\s*///.*$', '', source, flags=re.MULTILINE)
    (p / 'harness.rs').write_text(source)
    subprocess.run(['rustc','--edition=2024','-A','dead_code','-A','private_interfaces','-A','unused_imports','-o',str(p/'fixture'),str(p/'harness.rs')],check=True)
    subprocess.run([str(p/'fixture')],check=True)
