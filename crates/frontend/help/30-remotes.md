id: remotes
title: Remotes and syncing

Track keeps a local copy of every show, movie and person in your library and
updates it from external databases. A *remote* is the identifier linking an
item to one of those sites: TMDB, TheTVDB, TVmaze, IMDb, AniDB, XEM or a
scene release name.

## What comes from where

Each metadata source provides different kinds of information:

| Source | Base | Dates | Credits |
| - | - | - | - |
| TMDB | yes | yes | yes |
| TheTVDB | yes | yes | |
| TVmaze | | yes | |

- *Base* covers the title, overview, seasons and episodes.
- *Dates* are air and release dates.
- *Credits* are the cast and crew.

Base data and credits come from the highest-priority enabled source in
**Settings > Sources & dates > Sync sources**; air and release dates are
merged across all enabled sources.

The other remotes do not provide base metadata, dates or credits, and serve
specific roles instead:

- **IMDb** links to the title's IMDb page and helps look up its TVmaze ID
  when no TheTVDB remote is present.
- **XEM** (thexem.info) maps episode numbers between sites and tracks
  [other names](names) for a show and its seasons (see [Other numberings and
  names](numberings)). During a sync, track looks up XEM through the show's
  TheTVDB or AniDB ID and adds it automatically. While enabled, syncing keeps
  those mappings and names up to date and links to the show's XEM page once
  found.
- **AniDB** links to the show's AniDB page. A show can have more than one, for
  example when an anime lists each broadcast part (cour) separately.
- **Scene** records the name release groups use for the show. It has no web
  page to link to.

## Editing remotes

Open a show or movie's ![Settings](button:cog-6-tooth) settings and choose
![Edit remotes](icon:identification) **Edit remotes**. From there you can
disable, edit, remove or drag remotes to reorder them.

Each remote's **Syncs** switches let you override which kinds of data it
provides for that title; **Use default** restores the global order from
Settings. ![Clear cache](icon:arrow-path) **Clear cache** discards cached
responses for the item and fetches fresh data.

![The remotes of a show: TMDB, TheTVDB and IMDb, each with its switches and
actions](images/remotes.webp)

Identifier formats by site:

- **TMDB, TheTVDB, TVmaze and AniDB**: numeric IDs.
- **IMDb**: an `tt` ID such as `tt1234567`.
- **XEM**: the lookup source and ID (such as `tvdb/424536`), plus an optional
  slug holding XEM's own numeric show ID (such as `6743` for
  `thexem.info/xem/show/6743`).

## Syncing

Tracked titles refresh automatically when **Automatic sync** is enabled under
**Settings > Sync**. To sync a title immediately, press
![Sync](button:arrow-path) on its page. To refresh a single episode, choose
**Sync episode** from that episode's actions menu.

Every sync runs as a background task in the ![Queue](icon:queue-list)
**Queue**, where you can see what is queued next, what finished and what
failed. Administrators can run a task immediately, remove it, or trigger
**Sync all**.
