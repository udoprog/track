use core::iter;
use core::ops::Deref;

use std::rc::Rc;

pub(crate) use because::Context as CustomContext;

use gloo::utils::errors::{JsError, NotJsError};
use musli_web::web;
use wasm_bindgen::JsValue;
use yew::html::ImplicitClone;

#[derive(Clone)]
pub(crate) struct RcError {
    error: Rc<Error>,
}

impl ImplicitClone for RcError {}

impl From<Error> for RcError {
    #[inline]
    fn from(error: Error) -> Self {
        Self {
            error: Rc::new(error),
        }
    }
}

impl PartialEq for RcError {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.error, &other.error)
    }
}

impl Deref for RcError {
    type Target = Error;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.error
    }
}

#[derive(because::Error)]
pub(crate) struct Error {
    pub(crate) message: Message,
    source: Option<Box<Source>>,
}

/// One variant per distinct operation, so a failure's displayed message points
/// at exactly what was being attempted. Variants carry the relevant parameters
/// when the failing handler already has them in scope, to aid troubleshooting.
#[derive(Debug, Clone, because::Message)]
pub(crate) enum Message {
    #[message("WebSocket Error")]
    WebSocketError,
    #[message("Missing window")]
    MissingWindow,
    #[message("Missing history API")]
    MissingHistory,
    #[message("Reading location pathname")]
    ReadingPathname,
    #[message("Pushing browser history state")]
    PushState,
    #[message("Replacing browser history state")]
    ReplaceState,
    #[message("Loading pending")]
    LoadingPending,
    #[message("Loading schedule")]
    LoadingSchedule,
    #[message("Loading config")]
    LoadingConfig,
    #[message("Loading show")]
    LoadingShow,
    #[message("Loading seasons")]
    LoadingSeasons,
    #[message("Loading credits")]
    LoadingCredits,
    #[message("Loading people")]
    LoadingPersons,
    #[message("Loading person")]
    LoadingPerson,
    #[message("Loading watch history")]
    LoadingHistory,
    #[message("Loading person credits")]
    LoadingPersonCredits,
    #[message("Loading episodes")]
    LoadingEpisodes,
    #[message("Loading releases")]
    LoadingReleases,
    #[message("Loading translations")]
    LoadingTranslations,
    #[message("Loading episode cache")]
    LoadingEpisodeCache,
    #[message("Clearing episode cache")]
    PurgingEpisodeCache,
    #[message("Loading season images")]
    LoadingSeasonImages,
    #[message("Marking watched")]
    MarkingWatched,
    #[message("Undoing watched")]
    UndoingWatched,
    #[message("Moving watch entry")]
    MovingWatched,
    #[message("Switching between watched and ignored")]
    SwitchingIgnored,
    #[message("Skipping episode")]
    SkippingEpisode,
    #[message("Loading movies")]
    LoadingMovies,
    #[message("Loading watch history")]
    LoadingWatched,
    #[message("Saving config")]
    SavingConfig,
    #[message("Removing watch")]
    RemovingWatched,
    #[message("Removing movie")]
    RemovingMovie,
    #[message("Untracking show")]
    UntrackingShow,
    #[message("Updating movie tracking")]
    UntrackingMovie,
    #[message("Removing show")]
    RemovingShow,
    #[message("Syncing show")]
    SyncingShow,
    #[message("Syncing episode")]
    SyncingEpisode,
    #[message("Syncing movie")]
    SyncingMovie,
    #[message("Syncing person")]
    SyncingPerson,
    #[message("Deleting person")]
    DeletingPerson,
    #[message("Syncing all media")]
    SyncingAll,
    #[message("Toggling remote source")]
    SettingRemoteEnabled,
    #[message("Setting remote sync kinds")]
    SettingRemoteSyncKinds,
    #[message("Reordering remotes")]
    ReorderingRemotes,
    #[message("Editing remotes")]
    EditingRemotes,
    #[message("Adding to up next")]
    AddingPending,
    #[message("Removing from up next")]
    RemovingPending,
    #[message("Selecting image")]
    SelectingImage,
    #[message("Clearing image")]
    ClearingImage,
    #[message("Setting language to {0:?}")]
    SettingLanguage(api::Locale),
    #[message("Setting release dates")]
    SettingReleaseFilters,
    #[message("Setting specials handling to {0}")]
    SettingIncludeSpecials(api::IncludeSpecials),
    #[message("Setting air dates")]
    SettingAirDateFilters,
    #[message("Setting episode numbering")]
    SettingNumbering,
    #[message("Loading episode numbering")]
    LoadingNumbering,
    #[message("Setting automatic sync to {0}")]
    SettingAutoSync(bool),
    #[message("Loading tasks")]
    LoadingTasks,
    #[message("Searching")]
    Searching,
    #[message("Tracking show")]
    TrackingShow,
    #[message("Tracking movie")]
    TrackingMovie,
    #[message("Setting outline style")]
    SetOutlineStyle,
    #[message("Capturing outline pointer")]
    CapturingOutlinePointer,
    #[message("Releasing outline pointer")]
    ReleasingOutlinePointer,
    #[message("Setting storage item")]
    SetStorageItem,
}

impl Error {
    pub(crate) fn sources(&self) -> impl Iterator<Item = &dyn core::error::Error> {
        iter::successors(Some(self as &dyn core::error::Error), |e| e.source())
    }
}

impl From<web::Error> for Error {
    #[inline]
    fn from(error: web::Error) -> Self {
        Error {
            message: Message::WebSocketError,
            source: Some(Box::new(Source::from(error))),
        }
    }
}

#[derive(Debug, because::Source)]
enum Source {
    Web(web::Error),
    Js(JsError),
    NotJs(NotJsError),
}

/// Goes through [`JsError`] since the `Debug` of a [`JsValue`] includes the
/// stack trace.
impl From<JsValue> for Source {
    #[inline]
    fn from(value: JsValue) -> Self {
        match JsError::try_from(value) {
            Ok(error) => Source::Js(error),
            Err(error) => Source::NotJs(error),
        }
    }
}
