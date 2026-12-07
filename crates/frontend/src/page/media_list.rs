use std::collections::HashSet;

use api::TimeInfo;
use gloo::events::EventListener;
use musli_web::web03::prelude::*;
use musli_web::yew023::ContextExt;
use wasm_bindgen::JsCast as _;
use web_sys::HtmlImageElement;
use yew::prelude::*;

use crate::background::Background;
use crate::class;
use crate::error::{CustomContext, Error, Message};
use crate::router::{
    MediaQuery, MediaSelection, NextFilter, Route, Router, ShowDetailQuery, SortField,
    TrackedFilter,
};
use crate::ui::{Button, Image, Link, MarkTimeMenu, MediaKindToggle, Pager, SortMenu, TimePreset};

/// The fields the list can be sorted by, as `(value, label)`.
const SORTS: &[(&str, &str)] = &[
    ("title", "Title"),
    ("release", "Release date"),
    ("watched", "Last watched"),
];

const PAGE_SIZE: usize = 36;

/// Identifies a list item across reloads.
type PickKey = (api::MediaKind, u64);

fn pick_key(m: &api::MediaItem) -> PickKey {
    (m.kind, m.id)
}

/// Route to the detail view for a list item of the given kind.
fn detail_route(kind: api::MediaKind, id: u64) -> Route {
    match kind {
        api::MediaKind::Shows => {
            Route::ShowDetail(api::ShowId::new(id), ShowDetailQuery::default())
        }
        api::MediaKind::Movies => Route::MovieDetail(api::MovieId::new(id)),
    }
}

pub(crate) struct MediaList {
    channel: ws::Channel,
    items: Vec<api::MediaItem>,
    /// Indices into `items` for the current filter/selection in the active sort
    /// order. Maintained on every input change so `view` neither reallocates nor
    /// re-sorts per render.
    order: Vec<usize>,
    filter: String,
    page: usize,
    sort: SortField,
    desc: bool,
    tracked: TrackedFilter,
    next: NextFilter,
    selection: MediaSelection,
    time: TimeInfo,
    _time_handle: ContextHandle<TimeInfo>,
    background: Background,
    router: Router,
    _broadcast: ws::Listener,
    list_req: ws::Request,
    _mark_req: ws::Request,
    _track_req: ws::Request,
    /// Items picked for a bulk action, kept to those the filters show.
    picked: HashSet<PickKey>,
    /// The item picked last, where a shift-click range starts.
    pick_anchor: Option<PickKey>,
    /// Clears the picked items on Escape while any are picked.
    _pick_escape: Option<EventListener>,
    /// The scope picked for Mark next, overriding the one the Next filter implies.
    pick_scope: Option<api::EpisodeScope>,
    /// Bulk requests in flight, and how many have yet to answer.
    _bulk_reqs: ws::Requests,
    bulk_pending: usize,
    /// Shows the Mark next in flight has marked, and found no next episode in.
    next_marked: usize,
    next_missing: usize,
    /// What the last Mark next did, until dismissed or something else is picked.
    report: Option<String>,
    /// Backdrop URL last requested as the page background, to avoid re-emitting.
    applied_backdrop: Option<String>,
    /// The image element preloading the next backdrop, kept alive until it loads.
    _preload_img: Option<HtmlImageElement>,
    _preload_load: Option<EventListener>,
}

pub(crate) enum Msg {
    Channel(ws::ChannelEvent),
    AppBroadcast(Result<ws::Packet<api::AppBroadcast>, ws::Error>),
    Loaded(Result<ws::Packet<api::ListMedia>, ws::Error>),
    MarkWatched(u64, api::MarkTime),
    MarkWatchedDone(Result<ws::Packet<api::MarkWatched>, ws::Error>),
    /// Hover a row: drive the page background from its backdrop and keep it.
    HoverBackdrop(Option<String>),
    SetTracked(api::MediaKind, u64, bool),
    SetTrackedDone(Result<(), ws::Error>),
    /// Pick or unpick an item; with shift, pick the range from the last one.
    TogglePick(PickKey, bool),
    ClearPicked,
    SetScope(api::EpisodeScope),
    BulkMarkNext(api::MarkTime),
    BulkMarkNextDone(Result<ws::Packet<api::MarkNextEpisode>, ws::Error>),
    BulkMarkMovies(api::MarkTime),
    BulkTrack(bool),
    BulkDone(Message, Result<(), ws::Error>),
    DismissReport,
    Filter(String),
    SetSort(SortField),
    ToggleDir,
    CycleTracked,
    CycleNext,
    SetSelection(MediaSelection),
    SetPage(usize),
    SetTime(TimeInfo),
}

#[derive(Properties, PartialEq)]
pub(crate) struct Props {
    pub(crate) page: usize,
    pub(crate) filter: String,
    pub(crate) sort: SortField,
    pub(crate) desc: bool,
    pub(crate) tracked: TrackedFilter,
    pub(crate) next: NextFilter,
    pub(crate) selection: MediaSelection,
}

impl Component for MediaList {
    type Message = Msg;
    type Properties = Props;

    fn create(ctx: &Context<Self>) -> Self {
        let ws = ctx.handle();

        let channel = ws
            .channel()
            .on_change(ctx.link().callback(Msg::Channel))
            .open();
        let _broadcast = ws.on_broadcast(ctx.link().callback(Msg::AppBroadcast));

        let (time, _time_handle) = ctx
            .link()
            .context::<TimeInfo>(ctx.link().callback(Msg::SetTime))
            .expect("Expected a configured time zone");

        let (background, _) = ctx
            .link()
            .context::<Background>(Callback::noop())
            .expect("Expected background handle in context");

        let (router, _) = ctx
            .link()
            .context::<Router>(Callback::noop())
            .expect("Expected router in context");

        Self {
            channel,
            items: Vec::new(),
            order: Vec::new(),
            filter: ctx.props().filter.clone(),
            page: ctx.props().page,
            sort: ctx.props().sort,
            desc: ctx.props().desc,
            tracked: ctx.props().tracked,
            next: ctx.props().next,
            selection: ctx.props().selection,
            time,
            _time_handle,
            background,
            router,
            _broadcast,
            list_req: ws::Request::default(),
            _mark_req: ws::Request::default(),
            _track_req: ws::Request::default(),
            picked: HashSet::new(),
            pick_anchor: None,
            _pick_escape: None,
            pick_scope: None,
            _bulk_reqs: ws::Requests::new(),
            bulk_pending: 0,
            next_marked: 0,
            next_missing: 0,
            report: None,
            applied_backdrop: None,
            _preload_img: None,
            _preload_load: None,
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

    fn changed(&mut self, ctx: &Context<Self>, old_props: &Self::Properties) -> bool {
        let props = ctx.props();

        self.page = props.page;
        self.filter = props.filter.clone();
        self.sort = props.sort;
        self.desc = props.desc;
        self.tracked = props.tracked;
        self.next = props.next;
        self.selection = props.selection;

        // Only the order-affecting inputs warrant a rebuild; a bare page change
        // (e.g. from pagination) leaves the order untouched.
        if old_props.filter != props.filter
            || old_props.sort != props.sort
            || old_props.desc != props.desc
            || old_props.tracked != props.tracked
            || old_props.next != props.next
            || old_props.selection != props.selection
        {
            self.rebuild_order();
        }

        true
    }

    fn rendered(&mut self, _ctx: &Context<Self>, first_render: bool) {
        if first_render {
            self.background.title(Some("Media".to_string()));
        }

        // Drive the page background from the first backdrop on the current page.
        // Track the requested URL so we only react to changes (and never re-emit
        // the same value, since `SetBackground` always triggers a re-render).
        if let Some(url) = self.current_backdrop()
            && self.applied_backdrop.as_ref() != Some(&url)
        {
            self.applied_backdrop = Some(url.clone());
            self.preload_background(url);
        }
    }

    fn destroy(&mut self, _ctx: &Context<Self>) {
        self.background.title(None);
    }

    fn view(&self, ctx: &Context<Self>) -> Html {
        let link = ctx.link();

        let total = self.order.len();
        let total_pages = total.div_ceil(PAGE_SIZE).max(1);
        let page = self.page.min(total_pages - 1);

        let items = self.ordered().skip(page * PAGE_SIZE).take(PAGE_SIZE);

        let on_filter = link.callback(|e: InputEvent| {
            let input: web_sys::HtmlInputElement = e.target_unchecked_into();
            Msg::Filter(input.value())
        });

        let on_sort = link.callback(|value: &'static str| {
            Msg::SetSort(match value {
                "release" => SortField::Release,
                "watched" => SortField::Watched,
                _ => SortField::Title,
            })
        });

        let sort_value = match self.sort {
            SortField::Title => "title",
            SortField::Release => "release",
            SortField::Watched => "watched",
        };

        let dir_icon = if self.desc {
            class::ICON_BARS_ARROW_DOWN
        } else {
            class::ICON_BARS_ARROW_UP
        };
        let dir_title = if self.desc { "Descending" } else { "Ascending" };

        let (tracked_icon, tracked_label) = match self.tracked {
            TrackedFilter::All => (class::ICON_FUNNEL, "All"),
            TrackedFilter::Tracked => (class::ICON_EYE, "Tracked"),
            TrackedFilter::Untracked => (class::ICON_EYE_SLASH, "Untracked"),
        };

        let (next_icon, next_scope) = match self.next {
            NextFilter::All => (class::ICON_FORWARD, "any"),
            NextFilter::Regular => (class::ICON_FORWARD, "regular"),
            NextFilter::Specials => (class::ICON_SPARKLES, "specials"),
        };

        html! {
            <>
                // The app bar already says which page this is.
                <h1 class={sockel::class::VISUALLY_HIDDEN}>{"Media"}</h1>

                <div class={class::LIST_CONTROLS}>
                    <div class={class::SEARCH_FIELD}>
                        <span class={classes!(class::ICON, class::ICON_MAGNIFYING_GLASS)} aria-hidden="true" />
                        <input type="text" placeholder="Filter" aria-label="Filter media" value={self.filter.clone()} oninput={on_filter} />

                        if !self.filter.is_empty() {
                            <Button icon={class::ICON_X_MARK} title="Clear filter" onclick={link.callback(|_| Msg::Filter(String::new()))} />
                        }
                    </div>

                    <div class={classes!(class::CHIPS, sockel::class::CLUSTER)}>
                        <SortMenu
                            options={SORTS}
                            current={sort_value}
                            on_change={on_sort}
                        />

                        <Button icon={dir_icon} title={dir_title} class={class::CHIP} onclick={link.callback(|_| Msg::ToggleDir)} />

                        <Button icon={tracked_icon} title={format!("Showing: {tracked_label}")} label={tracked_label} class={classes!(class::CHIP, (self.tracked != TrackedFilter::All).then_some(class::SELECTED))} onclick={link.callback(|_| Msg::CycleTracked)} />

                        <Button icon={next_icon} title={format!("Next episode: {next_scope}")} label={format!("Next: {next_scope}")} class={classes!(class::CHIP, (self.next != NextFilter::All).then_some(class::SELECTED))} onclick={link.callback(|_| Msg::CycleNext)} />

                        <MediaKindToggle
                            selection={self.selection}
                            on_change={link.callback(Msg::SetSelection)}
                        />
                    </div>

                    <span class={classes!(class::LIST_COUNT, sockel::class::NUMERIC)}>{format!("{total} titles")}</span>

                    <Pager {page} pages={total_pages} on_page={link.callback(Msg::SetPage)} />
                </div>

                if self.list_req.is_pending() {
                    <div class={classes!(sockel::class::CLUSTER, sockel::class::NOWRAP, sockel::class::LOOSE, sockel::class::CENTER)}>
                        <span class={class::ITEM_INLINE_MORE}><span class={classes!(class::ICON, class::ICON_ARROW_PATH, class::SPIN)} aria-hidden="true" /></span>
                    </div>
                } else if items.len() == 0 {
                    <div class={classes!(sockel::class::CLUSTER, sockel::class::NOWRAP, sockel::class::LOOSE, sockel::class::CENTER)}>
                        <span class={class::ITEM_INLINE_MORE}>{"Nothing to show."}</span>
                    </div>
                } else {
                    <div class={class::MEDIA_GRID}>
                        { for items.into_iter().map(|m| self.view_card(ctx, m)) }
                    </div>

                    <div class={classes!(class::DESKTOP_ALIGN_END, sockel::class::CLUSTER, sockel::class::NOWRAP, sockel::class::LOOSE)}>
                        <Pager {page} pages={total_pages} on_page={link.callback(Msg::SetPage)} />
                    </div>

                    if !self.picked.is_empty() {
                        { self.view_selection_bar(ctx) }
                    }
                }

                // Always present, so screen readers announce what appears in it.
                <div class={class::TOAST_REGION} role="status">
                    if let Some(report) = &self.report {
                        <div class={class::TOAST}>
                            <span class={classes!(class::ICON, class::SUCCESS, class::ICON_CHECK_CIRCLE)} aria-hidden="true" />
                            <span class={class::FILL}>{report}</span>
                            <Button icon={class::ICON_X_MARK} class={class::TOAST_DISMISS} title="Dismiss" onclick={link.callback(|_| Msg::DismissReport)} />
                        </div>
                    }
                </div>
            </>
        }
    }
}

impl MediaList {
    fn try_update(&mut self, ctx: &Context<Self>, msg: Msg) -> Result<bool, Error> {
        match msg {
            Msg::Channel(event) => {
                if let ws::ChannelEvent::Failed(error) = event {
                    return Err(error.into());
                }

                if self.channel.is_open() {
                    self.load(ctx);
                } else {
                    self.items.clear();
                    self.rebuild_order();
                }

                Ok(true)
            }
            Msg::AppBroadcast(packet) => {
                let packet = packet?;
                let event = packet.decode_event()?;

                if packet.is_from(self.channel.id()) {
                    return Ok(false);
                }

                let relevant = matches!(
                    event.kind,
                    api::AppEventKind::MovieCreated { .. }
                        | api::AppEventKind::MovieChanged { .. }
                        | api::AppEventKind::MovieDeleted { .. }
                        | api::AppEventKind::ShowCreated { .. }
                        | api::AppEventKind::ShowChanged { .. }
                        | api::AppEventKind::ShowDeleted { .. }
                        | api::AppEventKind::WatchedChanged { .. }
                );

                if relevant && self.channel.is_open() {
                    self.load(ctx);
                }

                Ok(false)
            }
            Msg::Loaded(result) => {
                self.items = result
                    .context(Message::LoadingMovies)?
                    .decode()
                    .context(Message::LoadingMovies)?
                    .items;
                self.rebuild_order();
                Ok(true)
            }
            Msg::HoverBackdrop(url) => {
                // Track it as the applied backdrop so `rendered()`'s default
                // (first backdrop on the page) doesn't clobber the hovered one.
                if let Some(url) = url {
                    self.background.background(Some(url.clone()));
                    self.applied_backdrop = Some(url);
                }
                Ok(false)
            }
            Msg::MarkWatched(id, mark_time) => {
                if self.channel.is_open() {
                    self._mark_req = self
                        .channel
                        .request()
                        .body(api::MarkWatchedRequest {
                            kind: api::WatchedKind::Movie {
                                movie: api::MovieId::new(id),
                            },
                            mark_time,
                            ignored: false,
                        })
                        .on_packet(ctx.link().callback(Msg::MarkWatchedDone))
                        .send();
                }

                Ok(true)
            }
            Msg::MarkWatchedDone(result) => {
                let response = result
                    .context(Message::MarkingWatched)?
                    .decode()
                    .context(Message::MarkingWatched)?;

                self.background.offer_undo(&response);

                if self.channel.is_open() {
                    self.load(ctx);
                }

                Ok(false)
            }
            Msg::SetTracked(kind, id, tracked) => {
                if self.channel.is_open() {
                    self._track_req = match kind {
                        api::MediaKind::Shows => self
                            .channel
                            .request()
                            .body(api::UntrackShowRequest {
                                id: api::ShowId::new(id),
                                tracked,
                            })
                            .on_packet(ctx.link().callback(
                                |r: Result<ws::Packet<api::UntrackShow>, ws::Error>| {
                                    Msg::SetTrackedDone(r.map(drop))
                                },
                            ))
                            .send(),
                        api::MediaKind::Movies => self
                            .channel
                            .request()
                            .body(api::UntrackMovieRequest {
                                id: api::MovieId::new(id),
                                tracked,
                            })
                            .on_packet(ctx.link().callback(
                                |r: Result<ws::Packet<api::UntrackMovie>, ws::Error>| {
                                    Msg::SetTrackedDone(r.map(drop))
                                },
                            ))
                            .send(),
                    };
                }

                Ok(false)
            }
            Msg::SetTrackedDone(result) => {
                result.context(Message::TrackingShow)?;

                if self.channel.is_open() {
                    self.load(ctx);
                }

                Ok(false)
            }
            Msg::TogglePick(key, range) => {
                let position = |key: PickKey| {
                    self.order
                        .iter()
                        .position(|&i| pick_key(&self.items[i]) == key)
                };

                match (range, self.pick_anchor.and_then(position), position(key)) {
                    (true, Some(from), Some(to)) => {
                        let (from, to) = (from.min(to), from.max(to));
                        self.picked.extend(
                            self.order[from..=to]
                                .iter()
                                .map(|&i| pick_key(&self.items[i])),
                        );
                    }
                    _ => {
                        if !self.picked.remove(&key) {
                            self.picked.insert(key);
                        }
                    }
                }

                self.pick_anchor = Some(key);
                self.report = None;

                if self.picked.is_empty() {
                    self.clear_picked();
                } else if self._pick_escape.is_none() {
                    let clear = ctx.link().callback(|()| Msg::ClearPicked);

                    self._pick_escape = web_sys::window().map(|window| {
                        EventListener::new(&window, "keydown", move |e| {
                            if let Some(e) = e.dyn_ref::<web_sys::KeyboardEvent>()
                                && e.key() == "Escape"
                            {
                                clear.emit(());
                            }
                        })
                    });
                }

                Ok(true)
            }
            Msg::ClearPicked => {
                self.clear_picked();
                Ok(true)
            }
            Msg::SetScope(scope) => {
                self.pick_scope = Some(scope);
                Ok(true)
            }
            Msg::BulkMarkNext(mark_time) => {
                let scope = self.scope();

                if self.channel.is_open() {
                    self._bulk_reqs.clear();
                    self._bulk_reqs.extend(
                        self.picked
                            .iter()
                            .filter(|(kind, _)| *kind == api::MediaKind::Shows)
                            .map(|&(_, id)| {
                                self.channel
                                    .request()
                                    .body(api::MarkNextEpisodeRequest {
                                        show: api::ShowId::new(id),
                                        scope,
                                        mark_time,
                                    })
                                    .on_packet(ctx.link().callback(Msg::BulkMarkNextDone))
                                    .send()
                            }),
                    );
                    self.bulk_pending = self._bulk_reqs.len();
                    self.next_marked = 0;
                    self.next_missing = 0;
                }

                self.clear_picked();
                Ok(true)
            }
            Msg::BulkMarkNextDone(result) => {
                let result = result.context(Message::MarkingWatched).and_then(|packet| {
                    packet
                        .decode()
                        .context(Message::MarkingWatched)
                        .map(|r| r.marked.is_some())
                });

                match result {
                    Ok(true) => self.next_marked += 1,
                    Ok(false) => self.next_missing += 1,
                    Err(_) => {}
                }

                if self.bulk_answered(ctx) {
                    self.report = Some(next_report(self.next_marked, self.next_missing));
                }

                result?;
                Ok(true)
            }
            Msg::BulkMarkMovies(mark_time) => {
                if self.channel.is_open() {
                    self._bulk_reqs.clear();
                    self._bulk_reqs.extend(
                        self.picked
                            .iter()
                            .filter(|(kind, _)| *kind == api::MediaKind::Movies)
                            .map(|&(_, id)| {
                                self.channel
                                    .request()
                                    .body(api::MarkWatchedRequest {
                                        kind: api::WatchedKind::Movie {
                                            movie: api::MovieId::new(id),
                                        },
                                        mark_time,
                                        ignored: false,
                                    })
                                    .on_packet(ctx.link().callback(
                                        |r: Result<ws::Packet<api::MarkWatched>, ws::Error>| {
                                            Msg::BulkDone(Message::MarkingWatched, r.map(drop))
                                        },
                                    ))
                                    .send()
                            }),
                    );
                    self.bulk_pending = self._bulk_reqs.len();
                }

                self.clear_picked();
                Ok(true)
            }
            Msg::BulkTrack(tracked) => {
                if self.channel.is_open() {
                    self._bulk_reqs.clear();
                    self._bulk_reqs.extend(
                        self.items
                            .iter()
                            .filter(|m| m.tracked != tracked && self.picked.contains(&pick_key(m)))
                            .map(|m| match m.kind {
                                api::MediaKind::Shows => self
                                    .channel
                                    .request()
                                    .body(api::UntrackShowRequest {
                                        id: api::ShowId::new(m.id),
                                        tracked,
                                    })
                                    .on_packet(ctx.link().callback(
                                        |r: Result<ws::Packet<api::UntrackShow>, ws::Error>| {
                                            Msg::BulkDone(Message::TrackingShow, r.map(drop))
                                        },
                                    ))
                                    .send(),
                                api::MediaKind::Movies => self
                                    .channel
                                    .request()
                                    .body(api::UntrackMovieRequest {
                                        id: api::MovieId::new(m.id),
                                        tracked,
                                    })
                                    .on_packet(ctx.link().callback(
                                        |r: Result<ws::Packet<api::UntrackMovie>, ws::Error>| {
                                            Msg::BulkDone(Message::TrackingMovie, r.map(drop))
                                        },
                                    ))
                                    .send(),
                            }),
                    );
                    self.bulk_pending = self._bulk_reqs.len();
                }

                self.clear_picked();
                Ok(true)
            }
            Msg::BulkDone(message, result) => {
                self.bulk_answered(ctx);
                result.context(message)?;
                Ok(false)
            }
            Msg::DismissReport => {
                self.report = None;
                Ok(true)
            }
            Msg::Filter(s) => {
                self.filter = s;
                self.page = 0;
                self.rebuild_order();
                self.emit_navigate();
                Ok(true)
            }
            Msg::SetSort(sort) => {
                self.sort = sort;
                self.page = 0;
                self.rebuild_order();
                self.emit_navigate();
                Ok(true)
            }
            Msg::ToggleDir => {
                self.desc = !self.desc;
                self.page = 0;
                self.rebuild_order();
                self.emit_navigate();
                Ok(true)
            }
            Msg::CycleTracked => {
                self.tracked = self.tracked.next();
                self.page = 0;
                self.rebuild_order();
                self.emit_navigate();
                Ok(true)
            }
            Msg::CycleNext => {
                self.next = self.next.next();
                self.page = 0;
                self.rebuild_order();
                self.emit_navigate();
                Ok(true)
            }
            Msg::SetSelection(selection) => {
                self.selection = selection;
                self.page = 0;
                self.rebuild_order();
                self.emit_navigate();
                Ok(true)
            }
            Msg::SetPage(p) => {
                self.page = p;
                self.emit_navigate();
                Ok(true)
            }
            Msg::SetTime(time) => {
                self.time = time;
                Ok(true)
            }
        }
    }

    /// Rebuild `order` for the current filter/selection and active sort. Called
    /// whenever `items` or any ordering input changes.
    fn rebuild_order(&mut self) {
        let filter = self.filter.to_lowercase();

        self.order.clear();
        self.order.extend(
            self.items
                .iter()
                .enumerate()
                .filter(|(_, m)| self.selection.contains(m.kind))
                .filter(|(_, m)| match self.tracked {
                    TrackedFilter::All => true,
                    TrackedFilter::Tracked => m.tracked,
                    TrackedFilter::Untracked => !m.tracked,
                })
                .filter(|(_, m)| match self.next {
                    NextFilter::All => true,
                    NextFilter::Regular => m.next_regular,
                    NextFilter::Specials => m.next_specials,
                })
                .filter(|(_, m)| {
                    filter.is_empty()
                        || m.strings
                            .texts(api::StringKind::Title)
                            .any(|t| t.to_lowercase().contains(&filter))
                })
                .map(|(i, _)| i),
        );

        match self.sort {
            SortField::Title => self
                .order
                .sort_by_key(|&i| self.items[i].strings.title().map(str::to_lowercase)),
            SortField::Release => self.order.sort_by_key(|&i| self.items[i].date),
            SortField::Watched => self.order.sort_by_key(|&i| self.items[i].last_watched_at),
        }

        if self.desc {
            self.order.reverse();
        }

        if !self.picked.is_empty() {
            let shown = self
                .order
                .iter()
                .map(|&i| pick_key(&self.items[i]))
                .collect::<HashSet<_>>();

            self.picked.retain(|key| shown.contains(key));

            if self.picked.is_empty() {
                self.clear_picked();
            } else if self.pick_anchor.is_some_and(|key| !shown.contains(&key)) {
                self.pick_anchor = None;
            }
        }
    }

    fn clear_picked(&mut self) {
        self.picked.clear();
        self.pick_anchor = None;
        self._pick_escape = None;
        self.pick_scope = None;
    }

    /// The scope Mark next uses: the one picked, else the Next filter's.
    fn scope(&self) -> api::EpisodeScope {
        self.pick_scope.unwrap_or(match self.next {
            NextFilter::Specials => api::EpisodeScope::Specials,
            NextFilter::All | NextFilter::Regular => api::EpisodeScope::Regular,
        })
    }

    /// Count a bulk request as answered, reloading once the last one has.
    /// Returns whether it was the last.
    fn bulk_answered(&mut self, ctx: &Context<Self>) -> bool {
        self.bulk_pending = self.bulk_pending.saturating_sub(1);

        if self.bulk_pending > 0 {
            return false;
        }

        self._bulk_reqs.clear();
        self.load(ctx);
        true
    }

    /// Items matching the current filter/selection, ordered by the active sort,
    /// as maintained in `order`.
    fn ordered(&self) -> impl ExactSizeIterator<Item = &api::MediaItem> {
        self.order.iter().map(|&i| &self.items[i])
    }

    /// First backdrop set on the current page, used as the page background.
    fn current_backdrop(&self) -> Option<String> {
        let total_pages = self.order.len().div_ceil(PAGE_SIZE).max(1);
        let page = self.page.min(total_pages - 1);

        self.ordered()
            .skip(page * PAGE_SIZE)
            .take(PAGE_SIZE)
            .find_map(|m| m.backdrop.as_ref().map(|i| i.proxy_url()))
    }

    /// Preload `url` into an off-screen image, only switching the page
    /// background to it once the browser has the image ready. This avoids a
    /// flash of a half-loaded backdrop and lets the CSS cross-fade run smoothly.
    fn preload_background(&mut self, url: String) {
        let Ok(img) = HtmlImageElement::new() else {
            // Fall back to switching immediately if we can't preload.
            self.background.background(Some(url));
            return;
        };

        let background = self.background.clone();
        let load = EventListener::once(&img, "load", {
            let url = url.clone();
            move |_| background.background(Some(url))
        });

        img.set_src(&url);

        self._preload_img = Some(img);
        self._preload_load = Some(load);
    }

    fn emit_navigate(&self) {
        self.router.push(Route::Media(MediaQuery {
            page: self.page,
            filter: self.filter.clone(),
            sort: self.sort,
            desc: self.desc,
            tracked: self.tracked,
            next: self.next,
            selection: self.selection,
        }));
    }

    fn load(&mut self, ctx: &Context<Self>) {
        if !self.channel.is_open() {
            return;
        }

        self.list_req = self
            .channel
            .request()
            .body(api::ListMediaRequest)
            .on_packet(ctx.link().callback(Msg::Loaded))
            .send();
    }

    /// What can be done with the picked items, kept in view while any are
    /// picked. Offers only the actions that apply to them.
    fn view_selection_bar(&self, ctx: &Context<Self>) -> Html {
        let link = ctx.link();

        let (mut shows, mut movies, mut tracked, mut untracked) = (0, 0, false, false);

        for m in self
            .items
            .iter()
            .filter(|m| self.picked.contains(&pick_key(m)))
        {
            match m.kind {
                api::MediaKind::Shows => shows += 1,
                api::MediaKind::Movies => movies += 1,
            }

            tracked |= m.tracked;
            untracked |= !m.tracked;
        }

        let scope = self.scope();
        let regular = scope == api::EpisodeScope::Regular;

        let released = TimePreset::when_aired(
            class::ICON_CALENDAR,
            "Released",
            if movies == 1 {
                "When the movie was released"
            } else {
                "When each movie was released"
            },
        );

        html! {
            <div class={class::SELECTION_BAR} role="region" aria-label="Selected media">
                <span class={classes!(class::SELECTION_COUNT, sockel::class::NUMERIC)}>{picked_label(shows, movies)}</span>

                <div class={classes!(sockel::class::CLUSTER, sockel::class::TIGHT)}>
                    if shows > 0 {
                        <div class={classes!(class::CHIPS, sockel::class::CLUSTER)} role="group" aria-label="Mark the next episode from">
                            <Button class={classes!(class::CHIP, regular.then_some(class::SELECTED))} label="Regular" title="From the regular seasons" pressed={Some(regular)} onclick={link.callback(|_| Msg::SetScope(api::EpisodeScope::Regular))} />
                            <Button class={classes!(class::CHIP, (!regular).then_some(class::SELECTED))} label="Specials" title="From the specials" pressed={Some(!regular)} onclick={link.callback(|_| Msg::SetScope(api::EpisodeScope::Specials))} />
                        </div>

                        <MarkTimeMenu variant="primary" icon={class::ICON_FORWARD} label="Mark next" title="Mark the next episode of the selected shows watched" prompt="When did you watch them?" on_confirm={link.callback(Msg::BulkMarkNext)} />
                    }

                    if movies > 0 {
                        <MarkTimeMenu variant="primary" icon={class::ICON_CHECK} label="Mark watched" title="Mark the selected movies watched" prompt="When did you watch them?" preset={released} on_confirm={link.callback(Msg::BulkMarkMovies)} />
                    }

                    if untracked {
                        <Button icon={class::ICON_EYE} label="Track" title="Track the selected items" onclick={link.callback(|_| Msg::BulkTrack(true))} />
                    }

                    if tracked {
                        <Button icon={class::ICON_EYE_SLASH} label="Untrack" title="Stop tracking the selected items" onclick={link.callback(|_| Msg::BulkTrack(false))} />
                    }

                    <Button icon={class::ICON_X_MARK} label="Clear" title="Clear the selection" onclick={link.callback(|_| Msg::ClearPicked)} />
                </div>
            </div>
        }
    }

    fn view_card(&self, ctx: &Context<Self>, m: &api::MediaItem) -> Html {
        let id = m.id;
        let kind = m.kind;
        let route = detail_route(kind, id);

        let backdrop_url = m.backdrop.as_ref().map(|i| i.proxy_url());
        let onmouseover = ctx
            .link()
            .callback(move |_| Msg::HoverBackdrop(backdrop_url.clone()));

        let is_movie = matches!(m.kind, api::MediaKind::Movies);

        // When the filter matched an alternate-language title rather than the
        // primary one, surface that alt title so it's clear why the row matched.
        let primary_title = m.strings.title();
        let matched_alt = {
            let filter = self.filter.to_lowercase();
            let primary_matches = primary_title.is_some_and(|t| t.to_lowercase().contains(&filter));

            (!filter.is_empty() && !primary_matches)
                .then(|| {
                    m.strings
                        .texts(api::StringKind::Title)
                        .find(|t| t.to_lowercase().contains(&filter) && Some(*t) != primary_title)
                })
                .flatten()
        };

        let preset = m
            .date
            .map(|timestamp| TimePreset::at(class::ICON_CALENDAR, "Released", timestamp));

        let title = primary_title.unwrap_or("Untitled Media");
        let now = self.time.now();

        let key = pick_key(m);
        let picked = self.picked.contains(&key);
        let on_pick = ctx
            .link()
            .callback(move |e: MouseEvent| Msg::TogglePick(key, e.shift_key()));

        html! {
            <div key={format!("{kind:?}-{id}")} class={classes!(class::MEDIA_CARD, class::LIFT, sockel::class::STACK, sockel::class::TIGHT, picked.then_some(class::PICKED))} {onmouseover}>
                <Button class={classes!(class::MEDIA_PICK, picked.then_some(class::PICKED), (!self.picked.is_empty()).then_some(class::PICKING))} title={format!("Select {title}")} pressed={Some(picked)} onclick={on_pick}>
                    <span class={classes!(class::ICON, class::SM, class::ICON_CHECK)} aria-hidden="true" />
                </Button>

                <Link to={route.clone()} class={classes!(class::MEDIA_POSTER, class::ARTWORK)} decorative=true>
                    <Image class={class::POSTER} placeholder=true src={m.poster.clone()} alt={title.to_owned()} />

                    if m.last_watched_at.is_some() {
                        if m.unwatched_episodes > 0 {
                            <span class={classes!(class::MEDIA_BADGE, class::PARTIAL)} title={unwatched_label(m.unwatched_episodes)}>
                                <span class={classes!(class::ICON, class::SM, class::ICON_CHECK)} aria-hidden="true" />
                            </span>
                        } else {
                            <span class={class::MEDIA_BADGE} title="Watched">
                                <span class={classes!(class::ICON, class::SM, class::ICON_CHECK)} aria-hidden="true" />
                            </span>
                        }
                    }
                </Link>

                <div class={class::MEDIA_INFO}>
                    <Link to={route} class={class::MEDIA_TITLE} title={title.to_owned()}><>{title}</></Link>

                    if let Some(alt) = matched_alt {
                        <span class={classes!(class::MEDIA_META, sockel::class::TRUNCATE)} title={alt.to_owned()}>{format!("Alt: {alt}")}</span>
                    }

                    <span class={classes!(class::MEDIA_META, sockel::class::TRUNCATE)}>
                        if is_movie {
                            <span class={classes!(class::ICON, class::SM, class::ICON_FILM)} title="Movie" />
                        }

                        if let Some(ts) = m.date {
                            <span title={ts.human_date(self.time.clone()).to_string()}>{ts.date(self.time.clone()).year()}</span>
                        } else {
                            <span>{"No date"}</span>
                        }
                    </span>

                    <span class={classes!(class::MEDIA_META, sockel::class::TRUNCATE)}>
                        if let Some(ts) = m.last_watched_at {
                            <span title={ts.human_date(self.time.clone()).to_string()}>{format!("Watched {}", ts.relative_to(now))}</span>
                        } else {
                            <span>{"Not watched"}</span>
                        }
                    </span>

                    if is_movie || !m.tracked {
                        <div class={class::INPUT_GROUP}>
                            if is_movie {
                                <MarkTimeMenu quick=true variant="primary" icon={class::ICON_CHECK} title="Mark watched" prompt={format!("When did you watch {title}?")} {preset} on_confirm={ctx.link().callback(move |mark_time| Msg::MarkWatched(id, mark_time))} />
                            }

                            if !m.tracked {
                                <Button icon={class::ICON_EYE_SLASH} label="Track" title="Track" onclick={ctx.link().callback(move |_| Msg::SetTracked(kind, id, true))} />
                            }
                        </div>
                    }
                </div>
            </div>
        }
    }
}

/// How the selection bar counts the picked items.
fn picked_label(shows: usize, movies: usize) -> String {
    let count = |n: usize, one: &str, many: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {many}")
        }
    };

    match (shows, movies) {
        (shows, 0) => format!("{} selected", count(shows, "show", "shows")),
        (0, movies) => format!("{} selected", count(movies, "movie", "movies")),
        (shows, movies) => format!(
            "{} and {} selected",
            count(shows, "show", "shows"),
            count(movies, "movie", "movies")
        ),
    }
}

/// What a bulk Mark next did.
fn next_report(marked: usize, missing: usize) -> String {
    let shows = |n: usize| {
        if n == 1 {
            "1 show".to_owned()
        } else {
            format!("{n} shows")
        }
    };

    match missing {
        0 => format!("Marked the next episode of {}", shows(marked)),
        missing => format!(
            "Marked the next episode of {}; {} had no next episode",
            shows(marked),
            shows(missing)
        ),
    }
}

/// How a partly watched show's badge reads on hover.
fn unwatched_label(unwatched: u32) -> String {
    match unwatched {
        1 => "Partly watched: 1 episode to go".to_owned(),
        n => format!("Partly watched: {n} episodes to go"),
    }
}
