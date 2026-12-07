//! Anchored date/time picker (`MarkTimeMenu`) used by the mark-watched and
//! mark-pending flows: a "Now" preset, an optional caller-supplied
//! [`TimePreset`], and a custom date and time in native fields.

use web_sys::{Event, HtmlInputElement};
use yew::prelude::*;

use api::TimeInfo;

use crate::class;
use crate::ui::{Button, ContextMenu, Variant};

/// A quick preset that loads an instant into the picker without submitting.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Preset {
    /// The current time.
    Now,
    /// The caller-supplied [`TimePreset`].
    Supplied,
    /// A custom time.
    Custom,
}

/// A caller-supplied quick option shown alongside "Now". Built via [`TimePreset::at`]
/// for an exact instant or [`TimePreset::when_aired`] for an air/release date that
/// the server resolves per item (bulk flows).
#[derive(Clone, PartialEq)]
pub(crate) struct TimePreset {
    icon: AttrValue,
    label: AttrValue,
    kind: TimePresetKind,
}

#[derive(Clone, PartialEq)]
enum TimePresetKind {
    /// An exact instant: pre-fills the picker, confirms as `MarkTime::At`.
    At(api::Timestamp),
    /// Air/release date resolved per-item server-side: no pre-fill, confirms as
    /// `MarkTime::WhenAired`. Used by bulk flows. Carries a caller-supplied
    /// description of what instant each item resolves to (the menu has no access to
    /// the per-item air dates, so the wording must be passed in).
    WhenAired { description: AttrValue },
}

impl TimePreset {
    /// A preset that loads an exact instant into the picker.
    pub(crate) fn at(
        icon: impl Into<AttrValue>,
        label: impl Into<AttrValue>,
        timestamp: api::Timestamp,
    ) -> Self {
        Self {
            icon: icon.into(),
            label: label.into(),
            kind: TimePresetKind::At(timestamp),
        }
    }

    /// A preset that defers to each item's own server-resolved air/release date.
    /// `description` explains which instant that resolves to (e.g. "When each
    /// episode in Season 1 aired"), shown once selected.
    pub(crate) fn when_aired(
        icon: impl Into<AttrValue>,
        label: impl Into<AttrValue>,
        description: impl Into<AttrValue>,
    ) -> Self {
        Self {
            icon: icon.into(),
            label: label.into(),
            kind: TimePresetKind::WhenAired {
                description: description.into(),
            },
        }
    }
}

/// Offers marking as ignored instead of watched, at the chosen time.
#[derive(Clone, PartialEq)]
pub(crate) struct IgnoreChoice {
    prompt: AttrValue,
    on_confirm: Callback<api::MarkTime>,
}

impl IgnoreChoice {
    /// `prompt` replaces the popover's heading while "Ignored" is chosen.
    pub(crate) fn new(prompt: impl Into<AttrValue>, on_confirm: Callback<api::MarkTime>) -> Self {
        Self {
            prompt: prompt.into(),
            on_confirm,
        }
    }
}

#[derive(Properties, PartialEq)]
pub(crate) struct Props {
    #[prop_or_default]
    pub(crate) variant: Variant,
    /// The popover's icon, and the trigger's unless `trigger_icon` is given.
    #[prop_or_default]
    pub(crate) icon: Option<AttrValue>,
    #[prop_or_default]
    pub(crate) trigger_icon: Option<AttrValue>,
    /// The trigger's label at every width.
    #[prop_or_default]
    pub(crate) label: Option<AttrValue>,
    #[prop_or_default]
    pub(crate) title: AttrValue,
    /// Heading shown at the top of the popover.
    pub(crate) prompt: AttrValue,
    /// An optional caller-supplied quick option shown alongside "Now".
    #[prop_or_default]
    pub(crate) preset: Option<TimePreset>,
    /// The trigger confirms `Now` straight away, and a narrow button beside it
    /// opens the popover for choosing another time.
    #[prop_or_default]
    pub(crate) quick: bool,
    /// The trigger's label on mobile.
    #[prop_or_default]
    pub(crate) text: Option<AttrValue>,
    pub(crate) on_confirm: Callback<api::MarkTime>,
    /// Adds a choice between watched and ignored.
    #[prop_or_default]
    pub(crate) ignore: Option<IgnoreChoice>,
}

pub(crate) enum Msg {
    Open,
    Close,
    Confirm,
    ConfirmNow,
    SetTime(TimeInfo),
    SelectPreset(Preset),
    SetIgnored(bool),
    SetDate(String),
    SetClock(String),
}

/// A trigger button that opens an anchored popover for choosing a
/// [`api::MarkTime`]: a "Now" preset, an optional caller-supplied
/// [`TimePreset`], or a custom date and time. Shared by the "mark watched" and
/// "mark pending" flows.
pub(crate) struct MarkTimeMenu {
    /// Whether the popover is open.
    context_open: bool,
    time: TimeInfo,
    _time_handle: ContextHandle<TimeInfo>,
    /// The custom day.
    date: api::Date,
    hour: u8,
    minute: u8,
    /// The chosen preset. Drives which `MarkTime` variant is emitted on
    /// confirm.
    preset: Preset,
    /// Whether "Ignored" is chosen over "Watched".
    ignored: bool,
    /// The trigger button, anchored to by the popover.
    anchor: NodeRef,
}

impl MarkTimeMenu {
    /// Load the working date/time fields from an instant in the active timezone.
    fn load_from(&mut self, ts: api::Timestamp) {
        self.date = ts.date(self.time.clone());
        let (h, m) = ts.hour_minute(self.time.clone());
        self.hour = h;
        self.minute = m;
    }
}

/// Parse a date field's `YYYY-MM-DD`.
fn parse_date(value: &str) -> Option<api::Date> {
    let mut parts = value.splitn(3, '-');
    let year = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    api::Date::new(year, month, day)
}

/// Parse a time field's `HH:MM`.
fn parse_clock(value: &str) -> Option<(u8, u8)> {
    let (hour, minute) = value.split_once(':')?;
    let hour = hour.parse().ok().filter(|h| *h < 24)?;
    let minute = minute.get(..2)?.parse().ok().filter(|m| *m < 60)?;
    Some((hour, minute))
}

impl Component for MarkTimeMenu {
    type Message = Msg;
    type Properties = Props;

    fn create(ctx: &Context<Self>) -> Self {
        let (time, _time_handle) = ctx
            .link()
            .context::<TimeInfo>(ctx.link().callback(Msg::SetTime))
            .expect("Expected a configured time zone");

        let mut this = Self {
            context_open: false,
            time,
            _time_handle,
            date: api::Date::today(),
            hour: 0,
            minute: 0,
            preset: Preset::Now,
            ignored: false,
            anchor: NodeRef::default(),
        };

        this.load_from(this.time.now());
        this
    }

    fn update(&mut self, ctx: &Context<Self>, msg: Self::Message) -> bool {
        match msg {
            Msg::SetTime(time) => {
                self.time = time;
                false
            }
            Msg::Open => {
                self.load_from(self.time.now());
                self.preset = Preset::Now;
                self.ignored = false;
                self.context_open = true;
                true
            }
            Msg::Close => {
                self.context_open = false;
                true
            }
            Msg::ConfirmNow => {
                ctx.props().on_confirm.emit(api::MarkTime::Now);
                false
            }
            Msg::Confirm => {
                let mark = match self.preset {
                    Preset::Now => api::MarkTime::Now,
                    Preset::Supplied => match ctx.props().preset.as_ref().map(|p| &p.kind) {
                        Some(TimePresetKind::At(ts)) => api::MarkTime::At(*ts),
                        Some(TimePresetKind::WhenAired { .. }) => api::MarkTime::WhenAired,
                        None => return false,
                    },
                    Preset::Custom => match self.date.to_timestamp_at_zoned(
                        self.hour,
                        self.minute,
                        self.time.tz().clone(),
                    ) {
                        Ok(ts) => api::MarkTime::At(ts),
                        Err(_) => return true,
                    },
                };

                self.context_open = false;

                match self.ignore_choice(ctx) {
                    Some(ignore) => ignore.on_confirm.emit(mark),
                    None => ctx.props().on_confirm.emit(mark),
                }

                true
            }
            Msg::SetIgnored(ignored) => {
                self.ignored = ignored;
                true
            }
            Msg::SelectPreset(preset) => {
                let ts = match preset {
                    Preset::Now => Some(self.time.now()),
                    Preset::Supplied => match ctx.props().preset.as_ref().map(|p| &p.kind) {
                        Some(TimePresetKind::At(ts)) => Some(*ts),
                        Some(TimePresetKind::WhenAired { .. }) | None => None,
                    },
                    Preset::Custom => None,
                };

                // Pre-fill the custom fields when we have a concrete instant; a
                // bare "when aired" (bulk, server-resolved) just marks the preset.
                if let Some(ts) = ts {
                    self.load_from(ts);
                }

                self.preset = preset;
                true
            }
            Msg::SetDate(value) => {
                if let Some(date) = parse_date(&value) {
                    self.date = date;
                }

                false
            }
            Msg::SetClock(value) => {
                if let Some((hour, minute)) = parse_clock(&value) {
                    self.hour = hour;
                    self.minute = minute;
                }

                false
            }
        }
    }

    fn view(&self, ctx: &Context<Self>) -> Html {
        let link = ctx.link();
        let props = ctx.props();

        let (icon, prompt, confirm, confirm_icon) = match self.ignore_choice(ctx) {
            Some(ignore) => (
                props
                    .icon
                    .is_some()
                    .then_some(AttrValue::Static(class::ICON_NO_SYMBOL)),
                &ignore.prompt,
                "Ignore",
                class::ICON_NO_SYMBOL,
            ),
            None => (
                props.icon.clone(),
                &props.prompt,
                "Confirm",
                class::ICON_CHECK,
            ),
        };

        html! {
            <>
                if props.quick {
                    <Button icon={props.icon.clone().unwrap_or(AttrValue::Static(class::ICON_CHECK))} variant={props.variant} title={props.title.clone()} text={props.text.clone()} onclick={link.callback(|_| Msg::ConfirmNow)} />

                    <Button node_ref={self.anchor.clone()} icon={class::ICON_CHEVRON_DOWN} variant={props.variant} class={classes!(class::MARK_TIME_MORE, self.context_open.then_some(class::SELECTED))} title="Choose when" expanded={Some(self.context_open)} haspopup="dialog" onclick={link.callback(|_| Msg::Open)} />
                } else {
                    <Button node_ref={self.anchor.clone()} icon={props.trigger_icon.clone().or_else(|| props.icon.clone()).unwrap_or_default()} variant={props.variant} label={props.label.clone()} text={props.text.clone()} title={props.title.clone()} expanded={Some(self.context_open)} haspopup="dialog" onclick={link.callback(|_| Msg::Open)} />
                }

                if self.context_open {
                    <ContextMenu {icon} prompt={prompt.clone()} anchor={self.anchor.clone()} on_close={link.callback(|_| Msg::Close)}>
                        <div class={classes!(class::MARK_TIME, sockel::class::STACK, sockel::class::LOOSE)}>
                            if props.ignore.is_some() {
                                {self.view_outcome(ctx)}
                            }

                            {self.view_presets(ctx)}

                            if self.preset == Preset::Custom {
                                {self.view_fields(ctx)}
                            } else {
                                <div class={class::MARK_TIME_RESOLVED}>
                                    {self.view_resolved(ctx)}
                                </div>
                            }

                            <div class={class::MARK_TIME_ACTIONS}>
                                <Button icon={class::ICON_X_MARK} label="Cancel" title="Cancel" onclick={link.callback(|_| Msg::Close)} />

                                <Button icon={confirm_icon} label={confirm} title={confirm} variant={Variant::Primary} onclick={link.callback(|_| Msg::Confirm)} />
                            </div>
                        </div>
                    </ContextMenu>
                }
            </>
        }
    }
}

impl MarkTimeMenu {
    /// The caller's [`IgnoreChoice`] while "Ignored" is chosen.
    fn ignore_choice<'a>(&self, ctx: &'a Context<Self>) -> Option<&'a IgnoreChoice> {
        ctx.props().ignore.as_ref().filter(|_| self.ignored)
    }

    fn view_outcome(&self, ctx: &Context<Self>) -> Html {
        let link = ctx.link();

        let chip = |on: bool| classes!(class::CHIP, on.then_some(class::SELECTED));

        html! {
            <div class={classes!(class::CHIPS, sockel::class::CLUSTER)} role="group" aria-label="Mark as">
                <Button icon={class::ICON_CHECK} label="Watched" title="Mark as watched" class={chip(!self.ignored)} pressed={Some(!self.ignored)} onclick={link.callback(|_| Msg::SetIgnored(false))} />

                <Button icon={class::ICON_NO_SYMBOL} label="Ignored" title="Mark as ignored" class={chip(self.ignored)} pressed={Some(self.ignored)} onclick={link.callback(|_| Msg::SetIgnored(true))} />
            </div>
        }
    }

    /// The custom date and time, as the browser's own fields.
    fn view_fields(&self, ctx: &Context<Self>) -> Html {
        let link = ctx.link();

        let date = format!(
            "{:04}-{:02}-{:02}",
            self.date.year(),
            self.date.month(),
            self.date.day()
        );
        let clock = format!("{:02}:{:02}", self.hour, self.minute);

        let on_date = link.callback(|e: Event| {
            let input: HtmlInputElement = e.target_unchecked_into();
            Msg::SetDate(input.value())
        });

        let on_clock = link.callback(|e: Event| {
            let input: HtmlInputElement = e.target_unchecked_into();
            Msg::SetClock(input.value())
        });

        html! {
            <div class={class::MARK_TIME_FIELDS}>
                <label>
                    <span>{"Date"}</span>
                    <input type="date" class={sockel::class::INPUT} value={date} onchange={on_date} />
                </label>

                <label>
                    <span>{"Time"}</span>
                    <input type="time" class={sockel::class::INPUT} value={clock} onchange={on_clock} />
                </label>
            </div>
        }
    }

    /// A line saying the instant the chosen preset resolves to: a formatted
    /// timestamp for the concrete presets, or the caller-supplied description
    /// for the abstract "when aired" preset.
    fn view_resolved(&self, ctx: &Context<Self>) -> Html {
        let time = self.time.clone();

        match self.preset {
            Preset::Now => self.time.now().human_date_time(time).view(),
            Preset::Supplied => match ctx.props().preset.as_ref().map(|p| &p.kind) {
                Some(TimePresetKind::At(ts)) => ts.human_date_time(time).view(),
                Some(TimePresetKind::WhenAired { description }) => {
                    html!(<span>{description}</span>)
                }
                None => html!(),
            },
            Preset::Custom => html!(),
        }
    }

    fn view_presets(&self, ctx: &Context<Self>) -> Html {
        let link = ctx.link();
        let props = ctx.props();

        let chip = |on: bool| classes!(class::CHIP, on.then_some(class::SELECTED));

        html! {
            <div class={classes!(class::CHIPS, sockel::class::CLUSTER)} role="group" aria-label="When">
                <Button icon={class::ICON_CLOCK} label="Now" title="Now" class={chip(self.preset == Preset::Now)} pressed={Some(self.preset == Preset::Now)} onclick={link.callback(|_| Msg::SelectPreset(Preset::Now))} />

                {props.preset.as_ref().map(|preset| {
                    let on = self.preset == Preset::Supplied;

                    html! {
                        <Button key="preset-button" icon={preset.icon.clone()} label={preset.label.clone()} title={preset.label.clone()} class={chip(on)} pressed={Some(on)} onclick={link.callback(move |_| Msg::SelectPreset(Preset::Supplied))} />
                    }
                })}

                <Button icon={class::ICON_PENCIL_SQUARE} label="Custom" title="Custom time" class={chip(self.preset == Preset::Custom)} pressed={Some(self.preset == Preset::Custom)} onclick={link.callback(|_| Msg::SelectPreset(Preset::Custom))} />
            </div>
        }
    }
}
