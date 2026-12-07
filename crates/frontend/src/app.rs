use std::rc::Rc;

use api::{TimeInfo, TimeZone, Timestamp};
use auth::yew023::AuthContext;
use gloo::events::EventListener;
use gloo::timers::callback::{Interval, Timeout};
use musli_web::web03::prelude::*;
use musli_web::yew023::HandleProvider;
use yew::prelude::*;

use crate::active_tasks::ActiveTasksProvider;
use crate::background::{Background, BackgroundState, UndoWatched};
use crate::class;
use crate::error::{CustomContext, Error, Message, RcError};
use crate::page::{
    Account, Dashboard, MediaList, MovieDetail, PersonDetail, PersonList, Queue, Search, Settings,
    ShowDetail, Users,
};
use crate::router::{
    DashboardQuery, MediaQuery, PersonQuery, QueueQuery, Route, Router, RouterState, SearchQuery,
};
use crate::ui::{
    Button, ErrorBox, HelpControl, HelpModal, Link, Outline, OutlineControl, OutlineEntry,
    TopLanguages,
};

pub(super) struct App {
    /// The signed-in user, from the enclosing `AuthProvider`.
    auth: AuthContext,
    _auth_listener: ContextHandle<AuthContext>,
    channel: ws::Channel,
    ws: ws::Service,
    /// Connection state of the websocket, surfaced in the toolbar.
    ws_state: ws::State,
    time: TimeInfo,
    /// Normalized site title (config `page_title`, defaulting to `"Track"`).
    /// Drives both the toolbar and the tab-title fallback.
    site_title: AttrValue,
    top_languages: TopLanguages,
    error: Option<RcError>,
    /// Entries currently shown in the outline, pushed in by a consumer through
    /// [`OutlineControl`] and forwarded to [`Outline`]. `None` hides it.
    outline_entries: Rc<[OutlineEntry]>,
    /// Control handed to consumers via context.
    outline_control: OutlineControl,
    /// Opens the help modal from anywhere.
    help_control: HelpControl,
    /// The help modal, when open, and the section it opened at.
    help: Option<Option<AttrValue>>,
    router_state: RouterState,
    router: Router,
    background_state: BackgroundState,
    background: Background,
    _state_listener: ws::StateListener,
    _broadcast: ws::Listener,
    _config_req: ws::Request,
    _top_languages_req: ws::Request,
    /// The latest watch that can be undone, shown as a toast until it times out.
    undo: Option<UndoWatched>,
    _undo_timeout: Option<Timeout>,
    _undo_req: ws::Request,
    _tick_minute_interval: Interval,
    _history_listener: EventListener,
    onclearerror: Callback<()>,
    /// Keys the page, so a resync remounts it and it reloads everything.
    generation: u32,
}

pub(super) enum Msg {
    Channel(ws::ChannelEvent),
    WsState(ws::State),
    AppBroadcast(Result<ws::Packet<api::AppBroadcast>, ws::Error>),
    TickTime,
    PreferencesLoaded(Result<ws::Packet<api::GetPreferences>, ws::Error>),
    TopLanguagesLoaded(Result<ws::Packet<api::GetTopLanguages>, ws::Error>),
    /// A consumer set (or cleared) the outline contents.
    SetOutline(Rc<[OutlineEntry]>),
    OpenHelp(Option<AttrValue>),
    CloseHelp,
    WsError(ws::Error),
    Navigate(Route),
    Replace(Route),
    PopState,
    SetBackground(String),
    SetTitle(Option<String>),
    Error(Error),
    ClearError,
    OfferUndo(UndoWatched),
    Undo,
    DismissUndo,
    UndoDone(Result<ws::Packet<api::UndoWatched>, ws::Error>),
    AuthChanged(AuthContext),
}

/// How long the undo toast stays up.
const UNDO_TIMEOUT_MS: u32 = 8_000;

impl Component for App {
    type Message = Msg;
    type Properties = ();

    fn create(ctx: &Context<Self>) -> Self {
        let link = ctx.link();

        let (auth, _auth_listener) = link
            .context::<AuthContext>(link.callback(Msg::AuthChanged))
            .expect("Expected AuthContext in context");

        let ws = ws::connect(ws::Connect::location("/ws"))
            .close_before_unload()
            .on_error(link.callback(Msg::WsError))
            .build();

        // watchword's account and admin requests, and its live updates, share
        // the socket.
        auth.set_socket(Some(ws.handle().clone()));

        let channel = ws
            .handle()
            .channel()
            .on_change(link.callback(Msg::Channel))
            .open();

        let (ws_state, _state_listener) = ws.handle().on_state_change(link.callback(Msg::WsState));

        let _broadcast = ws
            .handle()
            .clone()
            .on_broadcast(link.callback(Msg::AppBroadcast));

        let outline_control = OutlineControl::new(link.callback(Msg::SetOutline));
        let help_control = HelpControl::new(link.callback(Msg::OpenHelp));

        let _tick_minute_interval = Interval::new(10_000, {
            let link = link.clone();
            move || link.send_message(Msg::TickTime)
        });

        let background_state = BackgroundState::new();

        let router_state = RouterState::new().expect("Setting up router");
        let _history_listener = router_state.on_change(link.callback(|()| Msg::PopState));

        let onerror = link.callback(Msg::Error);
        let onclearerror = link.callback(|()| Msg::ClearError);
        let on_navigate = link.callback(Msg::Navigate);
        let on_replace = link.callback(Msg::Replace);
        let on_background = link.callback(Msg::SetBackground);
        let on_title = link.callback(Msg::SetTitle);

        let router = Router::new(on_navigate, on_replace);

        let background = Background::new(
            on_background,
            on_title,
            onerror,
            link.callback(Msg::OfferUndo),
        );

        Self {
            auth,
            _auth_listener,
            channel,
            ws,
            ws_state,
            time: TimeInfo::new(TimeZone::system(), Timestamp::now()),
            site_title: AttrValue::from("Track"),
            top_languages: TopLanguages::default(),
            error: None,
            outline_entries: Rc::from([]),
            outline_control,
            help_control,
            help: None,
            router_state,
            router,
            _history_listener,
            background_state,
            background,
            _state_listener,
            _broadcast,
            _config_req: ws::Request::default(),
            _top_languages_req: ws::Request::default(),
            undo: None,
            _undo_timeout: None,
            _undo_req: ws::Request::default(),
            _tick_minute_interval,
            onclearerror,
            generation: 0,
        }
    }

    fn update(&mut self, ctx: &Context<Self>, msg: Self::Message) -> bool {
        match self.try_update(ctx, msg) {
            Ok(render) => render,
            Err(e) => {
                self.background.error(e);
                false
            }
        }
    }

    fn view(&self, ctx: &Context<Self>) -> Html {
        html! {
            <>
                <div class={class::BACKGROUND}>
                    if let Some(url) = self.background_state.url() {
                        <div
                            key={url.to_owned()}
                            class={class::BACKGROUND_IMAGE}
                            style={format!("background-image: url('{url}')")}
                        />
                    }
                </div>

                <HandleProvider context={self.ws.handle()}>
                <ContextProvider<TimeInfo> context={self.time.clone()}>
                <ContextProvider<TopLanguages> context={self.top_languages.clone()}>
                <ContextProvider<Router> context={self.router.clone()}>
                <ContextProvider<Background> context={self.background.clone()}>
                <ContextProvider<OutlineControl> context={self.outline_control.clone()}>
                <ContextProvider<HelpControl> context={self.help_control.clone()}>
                <ActiveTasksProvider>
                    <div id="application">
                        if let Some(ref error) = self.error {
                            <div id="error">
                                <ErrorBox error={error.clone()} onclearerror={self.onclearerror.clone()} />
                            </div>
                        }

                        <Toolbar site_title={self.site_title.clone()} connected={self.ws_state.is_open()} section={Section::of(&self.router_state.route)} name={self.auth.user.name().to_owned()} admin={self.auth.is_admin()} />

                        <main id="content">
                            <div id="page" key={self.generation}>
                                { self.view_page() }
                            </div>

                            <Outline entries={self.outline_entries.clone()} />
                        </main>

                        if let Some(section) = &self.help {
                            <HelpModal section={section.clone()} on_close={ctx.link().callback(|()| Msg::CloseHelp)} />
                        }

                        // Always present, so screen readers announce what appears in it.
                        <div class={class::TOAST_REGION} role="status">
                        if let Some(undo) = &self.undo {
                            <div class={class::TOAST}>
                                <span class={classes!(class::ICON, class::SUCCESS, class::ICON_CHECK_CIRCLE)} aria-hidden="true" />

                                <span class={class::FILL}>{match undo.kind {
                                    api::WatchedKind::Episode { .. } if undo.ignored => "Episode ignored",
                                    api::WatchedKind::Episode { .. } => "Episode marked as watched",
                                    api::WatchedKind::Movie { .. } => "Movie marked as watched",
                                }}</span>

                                <Button icon={class::ICON_ARROW_UTURN_LEFT} label="Undo" title="Undo" onclick={ctx.link().callback(|_| Msg::Undo)} />
                                <Button icon={class::ICON_X_MARK} class={class::TOAST_DISMISS} title="Dismiss" onclick={ctx.link().callback(|_| Msg::DismissUndo)} />
                            </div>
                        }
                        </div>
                    </div>
                </ActiveTasksProvider>
                </ContextProvider<HelpControl>>
                </ContextProvider<OutlineControl>>
                </ContextProvider<Background>>
                </ContextProvider<Router>>
                </ContextProvider<TopLanguages>>
                </ContextProvider<TimeInfo>>
                </HandleProvider>
            </>
        }
    }
}

impl App {
    fn load(&mut self, ctx: &Context<Self>) {
        if !self.channel.is_open() {
            return;
        }

        let link = ctx.link();

        self._config_req = self
            .channel
            .request()
            .body(api::GetPreferencesRequest)
            .on_packet(link.callback(Msg::PreferencesLoaded))
            .send();

        self._top_languages_req = self
            .channel
            .request()
            .body(api::GetTopLanguagesRequest)
            .on_packet(link.callback(Msg::TopLanguagesLoaded))
            .send();
    }

    fn try_update(&mut self, ctx: &Context<Self>, msg: Msg) -> Result<bool, Error> {
        match msg {
            Msg::Channel(event) => {
                if let ws::ChannelEvent::Failed(error) = event {
                    return Err(error.into());
                }
                self.load(ctx);
                Ok(true)
            }
            Msg::WsState(state) => {
                if self.ws_state == state {
                    return Ok(false);
                }

                self.ws_state = state;
                Ok(true)
            }
            Msg::AppBroadcast(result) => {
                let event = result?.decode_event()?;

                match event.kind {
                    api::AppEventKind::PreferencesChanged { preferences } => {
                        return Ok(self.apply_preferences(&preferences));
                    }
                    api::AppEventKind::SiteConfigChanged { site } => {
                        return Ok(self.apply_site_title(&site));
                    }
                    api::AppEventKind::TopLanguagesChanged { top_languages } => {
                        let next = TopLanguages(top_languages);

                        if next != self.top_languages {
                            self.top_languages = next;
                            return Ok(true);
                        }
                    }
                    api::AppEventKind::Resync => {
                        self.generation = self.generation.wrapping_add(1);
                        self.load(ctx);
                        return Ok(true);
                    }
                    _ => {}
                }

                Ok(false)
            }
            Msg::TickTime => {
                self.time = TimeInfo::new(self.time.tz().clone(), Timestamp::now());
                Ok(true)
            }
            Msg::TopLanguagesLoaded(result) => {
                let top_languages = result?.decode()?.top_languages;
                let next = TopLanguages(top_languages);

                if next != self.top_languages {
                    self.top_languages = next;
                    return Ok(true);
                }

                Ok(false)
            }
            Msg::SetOutline(entries) => {
                if self.outline_entries == entries {
                    return Ok(false);
                }

                self.outline_entries = entries;
                Ok(true)
            }
            Msg::OpenHelp(section) => {
                self.help = Some(section);
                Ok(true)
            }
            Msg::CloseHelp => Ok(self.help.take().is_some()),
            Msg::PreferencesLoaded(result) => {
                let response = result
                    .context(Message::LoadingConfig)?
                    .decode()
                    .context(Message::LoadingConfig)?;

                let title = self.apply_site_title(&response.site);
                Ok(self.apply_preferences(&response.preferences) || title)
            }
            Msg::WsError(e) => Err(e.into()),
            Msg::Navigate(route) => {
                if let Err(e) = self.router_state.navigate(&route) {
                    self.error = Some(RcError::from(e));
                }

                Ok(true)
            }
            Msg::Replace(route) => {
                if let Err(e) = self.router_state.replace(&route) {
                    self.error = Some(RcError::from(e));
                }

                Ok(true)
            }
            Msg::PopState => {
                if let Err(e) = self.router_state.on_pop() {
                    self.error = Some(RcError::from(e));
                }

                Ok(true)
            }
            Msg::SetBackground(background) => {
                if let Err(e) = self.background_state.set_background(background) {
                    self.error = Some(RcError::from(e));
                }

                Ok(true)
            }
            Msg::SetTitle(title) => {
                self.background_state.set_title(title);
                Ok(false)
            }
            Msg::Error(e) => {
                self.error = Some(RcError::from(e));
                Ok(true)
            }
            Msg::ClearError => {
                self.error = None;
                Ok(true)
            }
            Msg::OfferUndo(undo) => {
                let link = ctx.link().clone();
                self.undo = Some(undo);
                self._undo_timeout = Some(Timeout::new(UNDO_TIMEOUT_MS, move || {
                    link.send_message(Msg::DismissUndo)
                }));
                Ok(true)
            }
            Msg::Undo => {
                let Some(undo) = self.undo.take() else {
                    return Ok(false);
                };

                self._undo_timeout = None;

                self._undo_req = self
                    .channel
                    .request()
                    .body(api::UndoWatchedRequest {
                        id: undo.id,
                        kind: undo.kind,
                        pending_before: undo.pending_before,
                    })
                    .on_packet(ctx.link().callback(Msg::UndoDone))
                    .send();

                Ok(true)
            }
            Msg::DismissUndo => {
                self._undo_timeout = None;
                Ok(self.undo.take().is_some())
            }
            Msg::UndoDone(result) => {
                result.context(Message::UndoingWatched)?;
                Ok(false)
            }
            Msg::AuthChanged(auth) => {
                self.auth = auth;
                Ok(true)
            }
        }
    }

    /// Apply the user's theme and time zone. Returns whether the time zone
    /// changed (and a re-render is needed).
    fn apply_preferences(&mut self, preferences: &api::Preferences) -> bool {
        crate::theme::apply(preferences.theme);

        let tz = Self::tz_from_preferences(preferences);

        if *self.time.tz() != tz {
            self.time = TimeInfo::new(tz, self.time.now());
            return true;
        }

        false
    }

    /// Apply the site's title to the tab-title fallback and the toolbar.
    /// Returns whether the toolbar title changed (and a re-render is needed).
    fn apply_site_title(&mut self, site: &api::SiteConfig) -> bool {
        let title = Self::title_from_site(site);
        self.background_state.set_default_title(&title);

        if self.site_title != title {
            self.site_title = title.into();
            return true;
        }

        false
    }

    /// The effective site title: the configured `page_title`, or `"Track"` when
    /// it is empty/whitespace-only.
    fn title_from_site(site: &api::SiteConfig) -> String {
        let title = site.page_title.trim();

        if title.is_empty() {
            "Track".to_owned()
        } else {
            title.to_owned()
        }
    }

    fn tz_from_preferences(preferences: &api::Preferences) -> TimeZone {
        if !preferences.timezone.is_empty()
            && let Some(tz) = TimeZone::get(&preferences.timezone)
        {
            return tz;
        }

        TimeZone::system()
    }

    fn view_page(&self) -> Html {
        match self.router_state.route {
            Route::Dashboard(ref q) => {
                html! { <Dashboard page={q.page} week={q.week} week_start={q.week_start} range={q.range} view={q.view} selection={q.selection} filter={q.filter.clone()} /> }
            }
            Route::Queue(ref q) => html! {
                <Queue filter={q.filter} page={q.page} task={q.task} />
            },
            Route::Media(ref q) => html! {
                <MediaList page={q.page} filter={q.filter.clone()} sort={q.sort} desc={q.desc} tracked={q.tracked} next={q.next} selection={q.selection} />
            },
            Route::ShowDetail(show_id, ref q) => {
                html! {
                    <ShowDetail {show_id} season={q.season} orphaned={q.orphaned} />
                }
            }
            Route::MovieDetail(movie_id) => {
                html! { <MovieDetail {movie_id} /> }
            }
            Route::People(ref q) => html! {
                <PersonList page={q.page} filter={q.filter.clone()} sort={q.sort} desc={q.desc} />
            },
            Route::PersonDetail(person_id) => {
                html! { <PersonDetail {person_id} /> }
            }
            Route::Search(ref q) => html! {
                <Search selection={q.selection} filter={q.filter.clone()} />
            },
            Route::Settings(page) => {
                let admin = self.auth.is_admin();
                html! { <Settings {admin} {page} /> }
            }
            Route::Users => {
                if self.auth.is_admin() {
                    html! { <Users /> }
                } else {
                    html! {
                        <>
                            <sockel::PageHead title={html! {"Users"}} />
                            <p>{"Only administrators can manage users."}</p>
                        </>
                    }
                }
            }
            Route::Account => html! { <Account /> },
        }
    }
}

/// The toolbar entry a route belongs to, which is highlighted.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Dashboard,
    Media,
    People,
    Search,
    Queue,
    Settings,
    Users,
    Account,
}

impl Section {
    fn of(route: &Route) -> Self {
        match route {
            Route::Dashboard(..) => Section::Dashboard,
            Route::Media(..) | Route::ShowDetail(..) | Route::MovieDetail(..) => Section::Media,
            Route::People(..) | Route::PersonDetail(..) => Section::People,
            Route::Search(..) => Section::Search,
            Route::Queue(..) => Section::Queue,
            Route::Settings(..) => Section::Settings,
            Route::Users => Section::Users,
            Route::Account => Section::Account,
        }
    }
}

#[derive(Properties, PartialEq)]
struct ToolbarProps {
    site_title: AttrValue,
    /// Whether the websocket is currently connected.
    connected: bool,
    section: Section,
    /// The signed-in user's name, naming the account link.
    name: AttrValue,
    /// Whether the signed-in user is an administrator, who alone sees the
    /// users.
    admin: bool,
}

#[function_component]
fn Toolbar(props: &ToolbarProps) -> Html {
    let menu_open = use_state(|| false);
    let help = use_context::<HelpControl>();

    let on_menu_toggle = {
        let menu_open = menu_open.clone();
        Callback::from(move |_| menu_open.set(!*menu_open))
    };

    let close_menu = {
        let menu_open = menu_open.clone();
        Callback::from(move |()| menu_open.set(false))
    };

    let on_help = {
        let menu_open = menu_open.clone();

        Callback::from(move |_| {
            menu_open.set(false);

            if let Some(help) = &help {
                help.open(None);
            }
        })
    };

    let (connection_icon, connection_style, connection_title) = if props.connected {
        (class::ICON_SIGNAL, class::SUCCESS, "Connected")
    } else {
        (class::ICON_SIGNAL_SLASH, class::DANGER, "Disconnected")
    };

    html! {
        <header id="toolbar" class={classes!(class::TOOLBAR, class::TOOLBAR_PADDING, class::WRAP)}>
            <div class={classes!(sockel::class::CLUSTER, sockel::class::NOWRAP, sockel::class::SNUG)}>
                <Link to={Route::Dashboard(DashboardQuery::default())} class={class::SITE_TITLE} onclick={close_menu.clone()}>{ props.site_title.clone() }</Link>
            </div>

            <Button class={class::TOOLBAR_TOGGLE} icon={if *menu_open { class::ICON_X_MARK } else { class::ICON_BARS_3 }} title="Navigation" expanded={Some(*menu_open)} onclick={on_menu_toggle} />

            <nav class={classes!(class::TOOLBAR_DROPDOWN, class::WRAP, (!*menu_open).then_some(class::DESKTOP_ONLY))} aria-label="Main">
                <div class={classes!(class::TOOLBAR_ITEM, class::MOBILE_HAS_TEXT)} title={connection_title} role="img" aria-label={connection_title}>
                    <span class={classes!(class::ICON, connection_style, connection_icon)} aria-hidden="true" />
                    <span class={class::MOBILE_ONLY}>{connection_title}</span>
                </div>

                <Link to={Route::Dashboard(DashboardQuery::default())} class={classes!(class::TOOLBAR_ITEM, class::HAS_TEXT, (props.section == Section::Dashboard).then_some(class::ACTIVE))} title="Dashboard" current={props.section == Section::Dashboard} onclick={close_menu.clone()}>
                    <span class={classes!(class::ICON, class::ICON_RECTANGLE_STACK)} aria-hidden="true" />
                    <span>{"Dashboard"}</span>
                </Link>

                <Link to={Route::Media(MediaQuery::default())} class={classes!(class::TOOLBAR_ITEM, class::HAS_TEXT, (props.section == Section::Media).then_some(class::ACTIVE))} title="Media" current={props.section == Section::Media} onclick={close_menu.clone()}>
                    <span class={classes!(class::ICON, class::ICON_FILM)} aria-hidden="true" />
                    <span>{"Media"}</span>
                </Link>

                <Link to={Route::People(PersonQuery::default())} class={classes!(class::TOOLBAR_ITEM, class::HAS_TEXT, (props.section == Section::People).then_some(class::ACTIVE))} title="People" current={props.section == Section::People} onclick={close_menu.clone()}>
                    <span class={classes!(class::ICON, class::ICON_USERS)} aria-hidden="true" />
                    <span>{"People"}</span>
                </Link>

                <Link to={Route::Search(SearchQuery::default())} class={classes!(class::TOOLBAR_ITEM, class::HAS_TEXT, (props.section == Section::Search).then_some(class::ACTIVE))} title="Search" current={props.section == Section::Search} onclick={close_menu.clone()}>
                    <span class={classes!(class::ICON, class::ICON_MAGNIFYING_GLASS)} aria-hidden="true" />
                    <span>{"Search"}</span>
                </Link>

                <Link to={Route::Queue(QueueQuery::default())} class={classes!(class::TOOLBAR_ITEM, class::HAS_TEXT, (props.section == Section::Queue).then_some(class::ACTIVE))} title="Queue" current={props.section == Section::Queue} onclick={close_menu.clone()}>
                    <span class={classes!(class::ICON, class::ICON_QUEUE_LIST)} aria-hidden="true" />
                    <span>{"Queue"}</span>
                </Link>

                <Link to={Route::Settings(None)} class={classes!(class::TOOLBAR_ITEM, class::HAS_TEXT, (props.section == Section::Settings).then_some(class::ACTIVE))} title="Settings" current={props.section == Section::Settings} onclick={close_menu.clone()}>
                    <span class={classes!(class::ICON, class::ICON_COG_6_TOOTH)} aria-hidden="true" />
                    <span>{"Settings"}</span>
                </Link>

                if props.admin {
                    <Link to={Route::Users} class={classes!(class::TOOLBAR_ITEM, class::HAS_TEXT, (props.section == Section::Users).then_some(class::ACTIVE))} title="Users" current={props.section == Section::Users} onclick={close_menu.clone()}>
                        <span class={classes!(class::ICON, class::ICON_USER_GROUP)} aria-hidden="true" />
                        <span>{"Users"}</span>
                    </Link>
                }

                <sockel::IconButton class={classes!(class::TOOLBAR_ITEM, class::MOBILE_HAS_TEXT)} title="Help" haspopup=true onclick={on_help}>
                    <span class={classes!(class::ICON, class::ICON_QUESTION_MARK_CIRCLE)} aria-hidden="true" />
                    <span class={class::MOBILE_ONLY}>{"Help"}</span>
                </sockel::IconButton>

                <Link to={Route::Account} class={classes!(class::TOOLBAR_ITEM, class::HAS_TEXT, (props.section == Section::Account).then_some(class::ACTIVE))} title="Account" current={props.section == Section::Account} onclick={close_menu.clone()}>
                    <span class={classes!(class::ICON, class::ICON_USER_CIRCLE)} aria-hidden="true" />
                    <span>{props.name.clone()}</span>
                </Link>
            </nav>
        </header>
    }
}
