use wasm_bindgen_futures::{JsFuture, spawn_local};
use yew::prelude::*;

use sockel::{Button, ButtonVariant, Cluster, CodeSnippet, Gap, SectionHead, Stack};

use crate::{GITHUB, class};

const INSTALL: &str = "curl -fsSL https://udoprog.github.io/track/install.sh | sh";

const FROM_SOURCE: &str = "git clone https://github.com/udoprog/track
cd track
trug build --release
cargo install --path crates/track";

/// The strengths, as the crate docs give them: one frame each.
const STRENGTHS: &[(&str, &str)] = &[
    (
        "One binary",
        "The server and web app ship as a single executable, with no separate database server to set up. Start it and open a browser.",
    ),
    (
        "Local data",
        "Everything lives on your own machine in a single SQLite file. Your tracked titles, watch history and preferences export to plain-text JSON at any time.",
    ),
    (
        "Shared server, separate lists",
        "Everyone on the server shares one library of shows and movies, while keeping their own tracked list, watch history and preferences.",
    ),
];

struct Feature {
    title: &'static str,
    text: &'static str,
    /// The manual page that explains it.
    page: Option<(&'static str, &'static str)>,
}

/// What it does: one ticket each.
const FEATURES: &[Feature] = &[
    Feature {
        title: "See what's next",
        text: "The dashboard opens on What's Next, showing the next episode of every show you follow and any tracked movies you have not watched yet. Upcoming and a weekly Schedule show new episodes and movies as they air.",
        page: Some(("watching", "Marking things watched")),
    },
    Feature {
        title: "Keep your watch history",
        text: "Mark an episode or movie watched now, when it originally aired, or at any time you choose. You can also mark a whole season at once, and History lists every watch newest first, including rewatches.",
        page: Some(("watching#history", "Watch history")),
    },
    Feature {
        title: "Multiple metadata sources",
        text: "Pull titles, episodes, cast and air dates from TheTVDB, The Movie Database (TMDB) and TVmaze in your preferred language. Attach several sources to a title and choose which one takes priority.",
        page: Some(("remotes", "Remotes and syncing")),
    },
    Feature {
        title: "Alternate episode numberings",
        text: "Some shows, especially anime, split seasons differently across databases and release groups. Track pulls alternate episode numbers from XEM (a cross-reference for TheTVDB, AniDB and release-group numbering) and includes an editor to adjust how they line up.",
        page: Some(("numberings", "Other numberings and names")),
    },
    Feature {
        title: "Works on phones and desktops",
        text: "Every page adapts to smaller screens, and changes sync live across your devices. Mark an episode watched on your phone and it updates on your desktop right away.",
        page: None,
    },
    Feature {
        title: "Multi-user access",
        text: "Invite household members with one-time sign-in links, or let them sign in through Cloudflare Access. Run it on any machine, or deploy it as a Linux service.",
        page: Some(("users", "Managing users")),
    },
];

/// The made-up titles on the poster wall, with the hue of each poster.
const POSTERS: &[(&str, &str, u16)] = &[
    ("The Lighthouse Keepers", "Season 2", 205),
    ("Paper Moons", "Movie", 330),
    ("Northbound", "Season 1", 160),
    ("Glass Orchard", "Season 4", 35),
    ("Small Hours", "Movie", 265),
    ("Kite Season", "Season 3", 10),
    ("Copper Coast", "Movie", 120),
    ("The Ninth Floor", "Season 1", 290),
];

#[function_component]
fn CopyButton(props: &CopyProps) -> Html {
    let label = use_state(|| "Copy");

    let onclick = {
        let label = label.clone();
        let text = props.text.clone();

        Callback::from(move |_: MouseEvent| {
            let Some(window) = web_sys::window() else {
                return;
            };

            let promise = window.navigator().clipboard().write_text(&text);
            let label = label.clone();

            spawn_local(async move {
                match JsFuture::from(promise).await {
                    Ok(_) => label.set("Copied"),
                    Err(_) => label.set("Press Ctrl+C"),
                }
            });
        })
    };

    html! {
        <Button {onclick}>{ *label }</Button>
    }
}

#[derive(Properties, PartialEq)]
struct CopyProps {
    text: AttrValue,
}

#[derive(Properties, PartialEq)]
struct PosterProps {
    title: AttrValue,
    detail: AttrValue,
    hue: u16,
    #[prop_or_default]
    class: Classes,
}

/// A made-up poster: a ground in `hue`, a sun and hills, and the title.
#[function_component]
fn Poster(props: &PosterProps) -> Html {
    html! {
        <div class={classes!(class::POSTER, props.class.clone())} style={format!("--poster-hue: {}", props.hue)}>
            <span class={class::POSTER_ART} />
            <span class={class::POSTER_TITLE}>{ props.title.clone() }</span>
            <span class={class::POSTER_DETAIL}>{ props.detail.clone() }</span>
        </div>
    }
}

/// The hero's television, showing a What's Next card.
fn television() -> Html {
    html! {
        <div class={class::TV} aria-hidden="true">
            <div class={class::TV_SCREEN}>
                <div class={class::UP_NEXT}>
                    <Poster title="The Lighthouse Keepers" detail="S02" hue={205} class={class::POSTER_SMALL} />
                    <Stack gap={Gap::Tight}>
                        <span class={class::ON_AIR}>{ "What's next" }</span>
                        <strong>{ "The Lighthouse Keepers" }</strong>
                        <span class={class::MUTED}>{ "S02E05 · Low Tide" }</span>
                        <span class={class::MUTED}>{ "Aired yesterday" }</span>
                        <span class={class::UP_NEXT_BUTTON}>{ "✓ Mark watched" }</span>
                    </Stack>
                </div>
            </div>
            <div class={class::TV_STAND} />
        </div>
    }
}

#[function_component]
pub fn Home() -> Html {
    html! {
        <main class={class::HOME}>
            <section class={class::HERO}>
                <Stack gap={Gap::Loose}>
                    <div class={class::MARQUEE}>
                        <span class={class::MARQUEE_LABEL}>{ "Now showing" }</span>
                        <h1 class={class::HERO_TITLE}>{ "Know what to watch tonight" }</h1>
                    </div>
                    <p class={class::LEAD}>
                        { "track is a web app you run yourself to keep up with TV shows and \
                           movies. Add the titles you follow, check off episodes as you watch \
                           them, and see what is up next or airing this week." }
                    </p>
                    <Cluster>
                        <Button variant={ButtonVariant::Primary} href="#install">{ "Install" }</Button>
                        <Button href="#/manual/">{ "Read the manual" }</Button>
                        <Button variant={ButtonVariant::Ghost} href={GITHUB}>{ "GitHub" }</Button>
                    </Cluster>
                </Stack>
                { television() }
            </section>

            <section class={class::SECTION}>
                <ol class={class::STRIP}>
                    { for STRENGTHS.iter().map(|(title, text)| html! {
                        <li class={class::FRAME}>
                            <strong class={class::FRAME_TITLE}>{ *title }</strong>
                            <p class={class::MUTED}>{ *text }</p>
                        </li>
                    }) }
                </ol>
            </section>

            <section class={class::SECTION}>
                <Stack gap={Gap::Loose}>
                    <SectionHead title={html! { "What track does" }} />
                    <ul class={class::TICKETS}>
                        { for FEATURES.iter().enumerate().map(|(n, feature)| html! {
                            <li class={class::TICKET}>
                                <div class={class::TICKET_BODY}>
                                    <strong class={class::TICKET_TITLE}>{ feature.title }</strong>
                                    <p class={class::MUTED}>{ feature.text }</p>
                                    if let Some((id, label)) = feature.page {
                                        <a href={format!("#/manual/{id}")}>{ format!("{label} →") }</a>
                                    }
                                </div>
                                <div class={class::TICKET_STUB} aria-hidden="true">
                                    <span>{ "Admit one" }</span>
                                    <span class={class::TICKET_NUMBER}>{ format!("No. {:03}", n + 1) }</span>
                                </div>
                            </li>
                        }) }
                    </ul>
                </Stack>
            </section>

            <section class={class::SECTION}>
                <div class={class::SHELF}>
                    <Stack gap={Gap::Loose}>
                        <SectionHead title={html! { "Your library, on your shelf" }} />
                        <p>
                            { "Track only follows what you add. Search TMDB and TheTVDB, press \
                               Track, and the title joins your library with its seasons, cast, \
                               air dates and artwork, synced from the sources you choose. You can \
                               also pick which posters and backdrops to show from each title's \
                               gallery." }
                        </p>
                        <p>
                            <a href="#/manual/finding">{ "Finding and adding shows and movies →" }</a>
                        </p>
                    </Stack>
                    <div class={class::POSTER_WALL} aria-hidden="true">
                        { for POSTERS.iter().map(|(title, detail, hue)| html! {
                            <Poster title={*title} detail={*detail} hue={*hue} />
                        }) }
                    </div>
                </div>
            </section>

            <section class={class::SECTION} id="install">
                <Stack gap={Gap::Loose} flush=true>
                    <SectionHead title={html! { "Install" }} />
                    <p>
                        { "On Linux and macOS, install the latest release into " }
                        <code>{ "~/.local/bin" }</code>
                        { ":" }
                    </p>
                    <Cluster nowrap=true class={class::COMMAND}>
                        <CodeSnippet code={INSTALL} class={classes!(class::TERMINAL, sockel::class::GROW)} />
                        <CopyButton text={INSTALL} />
                    </Cluster>
                    <p class={class::MUTED}>
                        { "Set " }<code>{ "TRACK_INSTALL_DIR" }</code>{ " to install elsewhere, or " }
                        <code>{ "TRACK_VERSION" }</code>
                        { " to a release tag to pin a specific version. On Windows, download the \
                           zip archive from the " }
                        <a href={format!("{GITHUB}/releases")}>{ "GitHub releases page" }</a>
                        { "." }
                    </p>
                    <p>
                        { "Or build from source. The server embeds the web app, so build the \
                           frontend first with " }
                        <a href="https://github.com/udoprog/trug">{ "trug" }</a>
                        { ":" }
                    </p>
                    <Cluster nowrap=true class={class::COMMAND}>
                        <CodeSnippet code={FROM_SOURCE} class={classes!(class::TERMINAL, sockel::class::GROW)} />
                        <CopyButton text={FROM_SOURCE} />
                    </Cluster>
                    <p>
                        { "Run " }<code>{ "track" }</code>{ " and open " }
                        <code>{ "http://127.0.0.1:3000" }</code>
                        { ". On first start, the server prints a one-time registration link in \
                           its log. Open it to choose your administrator password, then add your \
                           free TheTVDB and TMDB API keys under Settings so track can search and \
                           sync shows and movies." }
                    </p>
                    <p>
                        <a href="#/manual/getting-started">{ "Getting started and API keys →" }</a>
                    </p>
                </Stack>
            </section>
        </main>
    }
}
