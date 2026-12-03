use crate::class;

/// The logo class of a source or numbering system by its id (`"tmdb"`), or
/// none for an id without a logo.
pub(crate) fn class(id: &str) -> Option<&'static str> {
    Some(match id {
        "imdb" => class::IMDB,
        "tmdb" => class::TMDB,
        "tvdb" => class::TVDB,
        "tvmaze" => class::TVMAZE,
        "xem" => class::XEM,
        "anidb" => class::ANIDB,
        "scene" => class::SCENE,
        "trakt" => class::TRAKT,
        "rage" => class::RAGE,
        _ => return None,
    })
}
