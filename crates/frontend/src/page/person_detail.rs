use api::TimeInfo;
use auth::yew023::{AuthContext, AuthSubscription};
use musli_web::web03::prelude::*;
use musli_web::yew023::ContextExt;
use yew::prelude::*;

use super::detail::{RemoteMsg, RemoteUpdate, Remotes};
use crate::active_tasks::SyncTarget;
use crate::background::Background;
use crate::class;
use crate::error::{CustomContext, Error, Message};
use crate::router::{PersonQuery, Route, Router, ShowDetailQuery};
use crate::ui::{
    Button, Confirm, DetailSkeleton, FormRow, Image, Link, Modal, RemoteEditor, RemoteSourceKind,
    SyncButton, TranslatedText, Variant,
};

/// Load state for the person this page renders.
enum PersonState {
    Loading,
    Missing,
    Loaded(Box<api::Person>),
}

pub(crate) struct PersonDetail {
    auth: AuthSubscription,
    channel: ws::Channel,
    person: PersonState,
    credits: Vec<api::PersonCredit>,
    remotes: Remotes,
    remote_editor: bool,
    settings: bool,
    confirming_delete: bool,
    remove_anchor: NodeRef,
    global_sync_kinds: Vec<api::SourceSyncKinds>,
    time: TimeInfo,
    _time_handle: ContextHandle<TimeInfo>,
    background: Background,
    router: Router,
    _broadcast: ws::Listener,
    _person_req: ws::Request,
    _credits_req: ws::Request,
    _config_req: ws::Request,
    _sync_req: ws::Request,
    _delete_req: ws::Request,
}

pub(crate) enum Msg {
    Auth(AuthContext),
    Channel(ws::ChannelEvent),
    AppBroadcast(Result<ws::Packet<api::AppBroadcast>, ws::Error>),
    PersonLoaded(Result<ws::Packet<api::GetPerson>, ws::Error>),
    CreditsLoaded(Result<ws::Packet<api::ListPersonCredits>, ws::Error>),
    ConfigLoaded(Result<ws::Packet<api::GetPreferences>, ws::Error>),
    SyncPerson,
    SyncDone(Result<ws::Packet<api::SyncPerson>, ws::Error>),
    OpenSettings,
    CloseSettings,
    AskDelete,
    CancelDelete,
    DeletePerson,
    DeleteDone(Result<ws::Packet<api::DeletePerson>, ws::Error>),
    SetTime(TimeInfo),
    OpenRemoteEditor,
    CloseRemoteEditor,
    Remote(RemoteMsg),
}

impl From<RemoteMsg> for Msg {
    #[inline]
    fn from(msg: RemoteMsg) -> Self {
        Msg::Remote(msg)
    }
}

#[derive(Properties, PartialEq)]
pub(crate) struct Props {
    pub(crate) person_id: api::PersonId,
}

impl Component for PersonDetail {
    type Message = Msg;
    type Properties = Props;

    fn create(ctx: &Context<Self>) -> Self {
        let ws = ctx.handle();

        let channel = ws
            .channel()
            .on_change(ctx.link().callback(Msg::Channel))
            .open();
        let _broadcast = ws.on_broadcast(ctx.link().callback(Msg::AppBroadcast));

        let (background, _) = ctx
            .link()
            .context::<Background>(Callback::noop())
            .expect("Expected background handle in context");

        let (router, _) = ctx
            .link()
            .context::<Router>(Callback::noop())
            .expect("Expected router in context");

        let (time, _time_handle) = ctx
            .link()
            .context::<TimeInfo>(ctx.link().callback(Msg::SetTime))
            .expect("Expected a configured time zone");

        Self {
            auth: AuthSubscription::new(ctx, Msg::Auth),
            channel,
            person: PersonState::Loading,
            credits: Vec::new(),
            remotes: Remotes::default(),
            remote_editor: false,
            settings: false,
            confirming_delete: false,
            remove_anchor: NodeRef::default(),
            global_sync_kinds: Vec::new(),
            time,
            _time_handle,
            background,
            router,
            _broadcast,
            _person_req: ws::Request::default(),
            _credits_req: ws::Request::default(),
            _config_req: ws::Request::default(),
            _sync_req: ws::Request::default(),
            _delete_req: ws::Request::default(),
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

    fn destroy(&mut self, _ctx: &Context<Self>) {
        self.background.title(None);
    }

    fn view(&self, ctx: &Context<Self>) -> Html {
        let person = match &self.person {
            PersonState::Loading => return html! { <DetailSkeleton /> },
            PersonState::Missing => {
                return html! {
                    <div class={classes!(sockel::class::CLUSTER, sockel::class::NOWRAP, sockel::class::LOOSE, sockel::class::CENTER)}>
                        <span class={class::ITEM_INLINE_MORE}>{"No such person"}</span>
                    </div>
                };
            }
            PersonState::Loaded(person) => person,
        };

        html! {
            <>
                <div class={classes!(sockel::class::STACK, sockel::class::LOOSE)}>
                    { self.view_header(ctx, person) }
                    { self.view_filmography() }
                </div>

                if self.settings {
                    { self.view_settings(ctx, person) }
                }

                if self.remote_editor {
                    <RemoteEditor
                        title={person.name.title().unwrap_or("Unknown").to_owned()}
                        kind={RemoteSourceKind::Person}
                        remotes={person.remotes.clone()}
                        on_add={ctx.link().callback(|(slug, remote)| RemoteMsg::AddRemote(slug, remote))}
                        on_edit={ctx.link().callback(|(id, slug, remote)| RemoteMsg::EditRemote(id, slug, remote))}
                        on_remove={ctx.link().callback(RemoteMsg::RemoveRemote)}
                        on_purge_cache={ctx.link().callback(RemoteMsg::PurgeRemoteCache)}
                        on_set_enabled={ctx.link().callback(|(id, enabled)| RemoteMsg::SetRemoteEnabled(id, enabled))}
                        on_reorder={ctx.link().callback(RemoteMsg::ReorderRemotes)}
                        on_set_sync_kinds={ctx.link().callback(|(id, kinds)| RemoteMsg::SetRemoteSyncKinds(id, kinds))}
                        global_sync_kinds={self.global_sync_kinds.clone()}
                        on_close={ctx.link().callback(|_| Msg::CloseRemoteEditor)}
                    />
                }
            </>
        }
    }
}

impl PersonDetail {
    fn try_update(&mut self, ctx: &Context<Self>, msg: Msg) -> Result<bool, Error> {
        match msg {
            Msg::Auth(auth) => Ok(self.auth.set(auth)),
            Msg::Channel(event) => {
                if let ws::ChannelEvent::Failed(error) = event {
                    return Err(error.into());
                }

                if self.channel.is_open() {
                    self.load(ctx);
                }

                Ok(true)
            }
            Msg::AppBroadcast(packet) => {
                let packet = packet?;
                let event = packet.decode_event()?;

                if packet.is_from(self.channel.id()) {
                    return Ok(false);
                }

                let id = ctx.props().person_id;

                match &event.kind {
                    api::AppEventKind::PersonChanged { person_id } if *person_id == id => {
                        if self.channel.is_open() {
                            self.load(ctx);
                        }
                        Ok(false)
                    }
                    // A person's filmography changes when a show/movie's credits sync.
                    api::AppEventKind::CreditsChanged { .. } => {
                        if self.channel.is_open() {
                            self.load(ctx);
                        }
                        Ok(false)
                    }
                    api::AppEventKind::TaskCompleted { task } => {
                        if matches!(&task.kind, api::TaskKind::SyncPerson { person_id, .. } if *person_id == id)
                        {
                            self.load(ctx);
                        }
                        Ok(false)
                    }
                    _ => Ok(false),
                }
            }
            Msg::PersonLoaded(result) => {
                let person = result
                    .context(Message::LoadingPerson)?
                    .decode()
                    .context(Message::LoadingPerson)?;

                match person {
                    Some(person) => {
                        self.background
                            .title(person.name.title().map(str::to_owned));
                        self.person = PersonState::Loaded(Box::new(person));
                    }
                    None => {
                        self.background.title(None);
                        self.person = PersonState::Missing;
                    }
                }

                Ok(true)
            }
            Msg::CreditsLoaded(result) => {
                self.credits = result
                    .context(Message::LoadingPersonCredits)?
                    .decode()
                    .context(Message::LoadingPersonCredits)?
                    .credits;
                Ok(true)
            }
            Msg::ConfigLoaded(result) => {
                let site = result
                    .context(Message::LoadingConfig)?
                    .decode()
                    .context(Message::LoadingConfig)?
                    .site;
                self.global_sync_kinds = site.sync_kinds;
                Ok(true)
            }
            Msg::SyncPerson => {
                let id = ctx.props().person_id;

                if self.channel.is_open() {
                    self._sync_req = self
                        .channel
                        .request()
                        .body(api::SyncPersonRequest { id })
                        .on_packet(ctx.link().callback(Msg::SyncDone))
                        .send();
                }

                Ok(true)
            }
            Msg::SyncDone(result) => {
                result.context(Message::SyncingPerson)?;
                Ok(false)
            }
            Msg::SetTime(time) => {
                self.time = time;
                Ok(true)
            }
            Msg::OpenSettings => {
                self.settings = true;
                Ok(true)
            }
            Msg::CloseSettings => {
                self.settings = false;
                Ok(true)
            }
            Msg::AskDelete => {
                self.confirming_delete = true;
                Ok(true)
            }
            Msg::CancelDelete => {
                self.confirming_delete = false;
                Ok(true)
            }
            Msg::DeletePerson => {
                let id = ctx.props().person_id;

                if self.channel.is_open() {
                    self._delete_req = self
                        .channel
                        .request()
                        .body(api::DeletePersonRequest { id })
                        .on_packet(ctx.link().callback(Msg::DeleteDone))
                        .send();
                }

                Ok(false)
            }
            Msg::DeleteDone(result) => {
                result.context(Message::DeletingPerson)?;
                // The person is gone; leave the page.
                self.router.push(Route::People(PersonQuery::default()));
                Ok(false)
            }
            Msg::OpenRemoteEditor => {
                self.remote_editor = true;
                self.settings = false;
                Ok(true)
            }
            Msg::CloseRemoteEditor => {
                self.remote_editor = false;
                // Opened from Settings, so closing goes back there.
                self.settings = true;
                Ok(true)
            }
            Msg::Remote(msg) => self.update_remote(ctx, msg),
        }
    }

    fn update_remote(&mut self, ctx: &Context<Self>, msg: RemoteMsg) -> Result<bool, Error> {
        let remotes = match &mut self.person {
            PersonState::Loaded(person) => Some(&mut person.remotes),
            _ => None,
        };

        match self.remotes.update(
            ctx.link(),
            &self.channel,
            ctx.props().person_id,
            remotes,
            msg,
        )? {
            RemoteUpdate::Render(render) => Ok(render),
            RemoteUpdate::Reload => {
                self.load(ctx);
                Ok(false)
            }
        }
    }

    fn load(&mut self, ctx: &Context<Self>) {
        if !self.channel.is_open() {
            return;
        }

        let id = ctx.props().person_id;

        self._person_req = self
            .channel
            .request()
            .body(api::GetPersonRequest { id })
            .on_packet(ctx.link().callback(Msg::PersonLoaded))
            .send();

        self._credits_req = self
            .channel
            .request()
            .body(api::ListPersonCreditsRequest { id })
            .on_packet(ctx.link().callback(Msg::CreditsLoaded))
            .send();

        self._config_req = self
            .channel
            .request()
            .body(api::GetPreferencesRequest)
            .on_packet(ctx.link().callback(Msg::ConfigLoaded))
            .send();
    }

    fn view_header(&self, ctx: &Context<Self>, person: &api::Person) -> Html {
        let link = ctx.link();
        let name = person.name.title().unwrap_or("Unknown").to_owned();

        html! {
            <div class={class::PERSON_DETAIL_HEADER} data-testid="person-header">
                <Image class={class::PERSON_DETAIL_PHOTO} placeholder={true} placeholder_icon={class::ICON_USER} src={person.profile.clone()} alt={name.clone()} />

                <div class={sockel::class::STACK}>
                    <sockel::PageHead title={html! {name}} subtitle={person.department.department().map(|d| html! {d.to_owned()})}>
                        <div class={class::INPUT_GROUP}>
                            <SyncButton target={SyncTarget::Person(person.id)} text="Sync" onclick={link.callback(|_| Msg::SyncPerson)} />
                            <Button icon={class::ICON_COG_6_TOOTH} title="Settings" onclick={link.callback(|_| Msg::OpenSettings)} />
                            if self.auth.is_admin() {
                                <Button node_ref={self.remove_anchor.clone()} icon={class::ICON_TRASH} variant={Variant::Danger} class={class::DETACHED} title="Delete person" expanded={Some(self.confirming_delete)} haspopup="dialog" onclick={link.callback(|_| Msg::AskDelete)} />

                                if self.confirming_delete {
                                    <Confirm prompt="Delete person" label={person.name.title().map(str::to_owned)} anchor={self.remove_anchor.clone()} on_confirm={link.callback(|_| Msg::DeletePerson)} on_cancel={link.callback(|_| Msg::CancelDelete)} />
                                }
                            }
                        </div>
                    </sockel::PageHead>

                    <div class={classes!(class::DETAIL_SOURCES, sockel::class::CLUSTER)}>
                        {for person.remotes.iter().filter_map(|r| {
                            let url = r.remote.person_url(r.slug.as_deref())?;
                            let id = r.remote.source().as_id();

                            Some(html! {
                                <a class={class::ITEM_INLINE_SOURCE} href={url} target="_blank" rel="noopener noreferrer" title={format!("Open on {id}")}>
                                    <span class={classes!(class::LOGO, crate::logo::class(id))} />
                                </a>
                            })
                        })}
                    </div>
                </div>

                <TranslatedText strings={person.biography.clone()} class={class::PERSON_BIOGRAPHY} />
            </div>
        }
    }

    fn view_settings(&self, ctx: &Context<Self>, person: &api::Person) -> Html {
        let link = ctx.link();

        let last_synced = person
            .last_synced_at
            .map(|ts| AttrValue::from(ts.human_date_time(self.time.clone())));

        html! {
            <Modal icon={class::ICON_COG_6_TOOTH} title="Settings" on_close={link.callback(|_| Msg::CloseSettings)}>
                <div class={sockel::form_rows(false)}>
                    <FormRow label="Last synced">
                        if let Some(ts) = last_synced {
                            <span title="Last synced at">{ts}</span>
                        } else {
                            <span class={class::TEXT_MUTED}>{"Never"}</span>
                        }

                        if !person.remotes.is_empty() {
                            <SyncButton target={SyncTarget::Person(person.id)} label="Sync now" onclick={link.callback(|_| Msg::SyncPerson)} />
                        }
                    </FormRow>

                    if self.auth.is_admin() {
                        <FormRow label="Remotes" hint="The TMDB, IMDb and other identifiers used to sync.">
                            <Button icon={class::ICON_IDENTIFICATION} label="Edit remotes" title="Edit remotes" onclick={link.callback(|_| Msg::OpenRemoteEditor)} />
                        </FormRow>
                    }
                </div>
            </Modal>
        }
    }

    fn view_filmography(&self) -> Html {
        if self.credits.is_empty() {
            return html! {};
        }

        // One card per show or movie, in order of first appearance, listing
        // every role the person had in it.
        let mut titles = Vec::<(&api::PersonCredit, Vec<String>)>::new();

        for credit in &self.credits {
            // Prefer the character (cast); fall back to the crew job.
            let role = credit
                .role
                .character()
                .or(credit.role.job())
                .map(str::to_owned);

            let at = match titles.iter().position(|(c, _)| c.owner == credit.owner) {
                Some(at) => at,
                None => {
                    titles.push((credit, Vec::new()));
                    titles.len() - 1
                }
            };

            if let Some(role) = role
                && !titles[at].1.contains(&role)
            {
                titles[at].1.push(role);
            }
        }

        html! {
            <section class={sockel::class::STACK} data-testid="filmography">
                <sockel::SectionHead title={html! {"Known for"}} />

                <div class={class::PERSON_GRID}>
                    { for titles.iter().map(|(c, roles)| self.view_credit(c, roles)) }
                </div>
            </section>
        }
    }

    fn view_credit(&self, credit: &api::PersonCredit, roles: &[String]) -> Html {
        let title = credit.title.title().unwrap_or("Untitled").to_owned();

        let route = match credit.owner {
            api::CreditOwner::Show(id) => Route::ShowDetail(id, ShowDetailQuery::default()),
            api::CreditOwner::Movie(id) => Route::MovieDetail(id),
        };

        html! {
            <Link to={route} class={classes!(class::PERSON_CARD, class::LIFT)}>
                <Image class={classes!(class::PERSON_PHOTO, class::ARTWORK)} placeholder={true} src={credit.poster.clone()} alt={title.clone()} />

                <div class={class::PERSON_INFO}>
                    <div class={class::PERSON_NAME}>{ title }</div>

                    if !roles.is_empty() {
                        <div class={classes!(class::PERSON_DEPARTMENT, class::PERSON_ROLES, class::TEXT_MUTED)} title={roles.join(", ")}>{ roles.join(", ") }</div>
                    }
                </div>
            </Link>
        }
    }
}
