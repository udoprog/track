use super::*;
use auth::Store as _;

#[test]
fn migrations_apply_on_fresh_db() {
    let c = OpenOptions::new()
        .extended_result_codes()
        .read_write()
        .create()
        .open_in_memory()
        .unwrap();

    do_migrations(&c).expect("migrations should apply");
}

#[test]
fn migrations_are_recorded_and_idempotent() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("test.db");

    let applied = || -> Result<Vec<String>> {
        let c = OpenOptions::new().read_write().open(&path)?;
        let mut q = c.prepare("SELECT id FROM migrations ORDER BY id")?;
        let mut ids = Vec::new();
        while let Some(id) = q.next::<String>()? {
            ids.push(id);
        }
        Ok(ids)
    };

    let mut embedded: Vec<String> = Migrations::iter().map(|id| id.to_string()).collect();
    embedded.sort();
    assert!(!embedded.is_empty(), "there is at least one migration");

    drop(Database::open(&path, OpenMode::Bulk, 1)?);
    assert_eq!(applied()?, embedded);

    drop(Database::open(&path, OpenMode::Bulk, 1)?);
    assert_eq!(applied()?, embedded);

    Ok(())
}

#[test]
fn read_only_open_neither_creates_nor_migrates() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("test.db");

    assert!(Database::open(&path, OpenMode::ReadOnly, 1).is_err());
    assert!(!path.exists());

    drop(Database::open(&path, OpenMode::Bulk, 1)?);
    drop(Database::open(&path, OpenMode::ReadOnly, 1)?);

    let mut ids: Vec<String> = Migrations::iter().map(|id| id.to_string()).collect();
    ids.sort();
    let last = ids.last().unwrap();

    let c = OpenOptions::new().read_write().open(&path)?;
    c.prepare("DELETE FROM migrations WHERE id = ?")?
        .execute((last.as_str(),))?;
    drop(c);

    let error = Database::open(&path, OpenMode::ReadOnly, 1).err().unwrap();
    assert!(error.to_string().contains(last.as_str()), "{error:#}");

    let c = OpenOptions::new().read_write().open(&path)?;
    let mut q = c.prepare("SELECT 1 FROM migrations WHERE id = ?")?;
    q.bind(last.as_str())?;
    assert!(
        q.next::<i64>()?.is_none(),
        "the pending migration was not applied"
    );

    Ok(())
}
/// A failed or panicking transaction leaves none of its writes behind, and the
/// write connection is usable afterwards.
#[tokio::test]
async fn transaction_rolls_back_on_error_and_panic() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("test.db");
    let db = Database::open(&path, OpenMode::Normal, 1)?;

    let failed = db
        .transaction(|s| -> Result<()> {
            s.set_config("first", "1")?;
            s.set_config("second", "2")?;
            anyhow::bail!("fails after both writes")
        })
        .await;

    assert!(failed.is_err());
    assert_eq!(
        count(
            &path,
            "SELECT COUNT(*) FROM config WHERE key IN ('first', 'second')"
        )?,
        0
    );

    let panicked = db
        .transaction(|s| -> Result<()> {
            s.set_config("first", "1")?;
            panic!("panics after a write")
        })
        .await;

    assert!(panicked.is_err());
    assert_eq!(
        count(&path, "SELECT COUNT(*) FROM config WHERE key = 'first'")?,
        0
    );

    db.transaction(|s| s.set_config("first", "1")).await?;
    assert_eq!(
        count(&path, "SELECT COUNT(*) FROM config WHERE key = 'first'")?,
        1
    );
    Ok(())
}

/// The connection settings of each mode reach the write connection and the
/// read connections alike.
#[tokio::test]
async fn open_modes_set_connection_pragmas() -> Result<()> {
    fn pragmas(c: &sqll::Connection) -> Result<(i64, String, i64, i64)> {
        let int = |pragma: &str| -> Result<i64> {
            let value = c.prepare(format!("PRAGMA {pragma}"))?.first(())?;
            value.context("pragma row")
        };

        let foreign_keys = int("foreign_keys")?;
        let synchronous = int("synchronous")?;
        let busy_timeout = int("busy_timeout")?;

        let journal_mode = c.prepare("PRAGMA journal_mode")?.first(())?;
        let journal_mode = journal_mode.context("pragma row")?;
        Ok((foreign_keys, journal_mode, synchronous, busy_timeout))
    }

    let dir = tempfile::tempdir()?;
    let path = dir.path().join("test.db");

    for (mode, write, read) in [
        (OpenMode::Bulk, (1, "off", 0, 0), (1, "delete", 0, 0)),
        (OpenMode::Normal, (1, "wal", 1, 5000), (1, "wal", 1, 5000)),
        (OpenMode::ReadOnly, (1, "wal", 2, 5000), (1, "wal", 2, 5000)),
    ] {
        let db = Database::open(&path, mode, 1)?;

        let w = db.inner.write(|s| pragmas(s.connection())).await??;
        let r = db.inner.read(|s| pragmas(s.connection())).await??;

        for (actual, expected) in [(w, write), (r, read)] {
            assert_eq!(
                (actual.0, actual.1.as_str(), actual.2, actual.3),
                expected,
                "{mode:?}"
            );
        }
    }

    Ok(())
}

fn ms(millis: i64) -> Timestamp {
    Timestamp::from_jiff(jiff::Timestamp::from_millisecond(millis).unwrap())
}

/// The air-window query drives the hourly per-episode sync: an episode qualifies
/// only while it sits inside the window around its air date, and only once its own
/// `last_synced_at` has aged past the interval. It is scoped by the same per-show
/// flags the show-level stale query honors.
#[tokio::test]
async fn episodes_needing_air_sync_respects_window_and_interval() {
    const WINDOW_HOURS: u32 = 24;
    const INTERVAL_HOURS: u32 = 1;

    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(dir.path().join("test.db"), OpenMode::Bulk, 1).unwrap();

    let now = Timestamp::now();
    let hours = |h: i64| now.saturating_add(api::Duration::from_hours(h));

    let root = db.test_root().await.unwrap();
    let show = api::ShowId::new(1);
    db.create_show(show, "", None, "").await.unwrap();
    db.set_show_tracked(root, show, true).await.unwrap();

    let season = api::SeasonNumber::from_ordinal(1);

    // Just aired, and about to air: both inside the +/-24h window.
    let recent = api::EpisodeId::new(1);
    let upcoming = api::EpisodeId::new(2);
    // Long past, far future, and undated: all outside it.
    let old = api::EpisodeId::new(3);
    let distant = api::EpisodeId::new(4);
    let undated = api::EpisodeId::new(5);

    for (id, number, aired) in [
        (recent, 1, Some(hours(-2))),
        (upcoming, 2, Some(hours(5))),
        (old, 3, Some(hours(-100))),
        (distant, 4, Some(hours(100))),
        (undated, 5, None),
    ] {
        db.upsert_episode(id, show, season, number, None, aired)
            .await
            .unwrap();
    }

    let due = |db: Database| async move {
        db.episodes_needing_air_sync(WINDOW_HOURS, INTERVAL_HOURS)
            .await
            .unwrap()
            .into_iter()
            .map(|(_, episode_id, _)| episode_id)
            .collect::<HashSet<_>>()
    };

    // Never-synced episodes inside the window are due immediately.
    assert_eq!(
        due(db.clone()).await,
        HashSet::from([recent, upcoming]),
        "only episodes inside the air window are due"
    );

    // A sync just now puts an episode back under the interval, so it stops being due
    // until an hour has passed - this is what makes the cadence hourly despite the
    // poll running every 15 minutes.
    db.set_episode_synced_at(recent, now).await.unwrap();
    assert_eq!(due(db.clone()).await, HashSet::from([upcoming]));

    // An hour and change later it comes due again.
    db.set_episode_synced_at(recent, hours(-2)).await.unwrap();
    assert_eq!(due(db.clone()).await, HashSet::from([recent, upcoming]));

    // A show excluded from auto-sync contributes no episodes at all.
    db.set_show_auto_sync(show, false).await.unwrap();
    assert!(due(db.clone()).await.is_empty());

    db.set_show_auto_sync(show, true).await.unwrap();
    db.set_show_tracked(root, show, false).await.unwrap();
    assert!(
        due(db.clone()).await.is_empty(),
        "a show nobody tracks contributes no episodes"
    );
}

/// Ignoring the pending episode must stamp the pending row with the *next* episode's air
/// date, so an unaired successor stays dormant until it falls inside the
/// dashboard cutoff - the same rule the mark-watched path follows.
#[tokio::test]
async fn ignoring_pending_episode_uses_next_air_date() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(dir.path().join("test.db"), OpenMode::Bulk, 1).unwrap();

    let root = db.test_root().await.unwrap();
    let show = api::ShowId::new(1);
    db.create_show(show, "", None, "").await.unwrap();
    db.set_show_tracked(root, show, true).await.unwrap();

    let season = api::SeasonNumber::from_ordinal(1);
    let e1 = api::EpisodeId::new(1);
    let e2 = api::EpisodeId::new(2);

    let now = ms(1_700_000_000_000);
    let aired = ms(1_699_000_000_000);
    let airs_later = ms(1_800_000_000_000);

    db.upsert_episode(e1, show, season, 1, None, Some(aired))
        .await
        .unwrap();
    db.upsert_episode(e2, show, season, 2, None, Some(airs_later))
        .await
        .unwrap();
    db.add_pending_episode(root, show, e1, now).await.unwrap();

    db.advance_pending_past_ignored(root, show, vec![e1], now)
        .await
        .unwrap();

    // E2 airs beyond the cutoff, so it is not on the dashboard yet.
    assert!(db.pending(root, now).await.unwrap().is_empty());

    // Once the cutoff reaches its air date it surfaces.
    let pending = db.pending(root, airs_later).await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].timestamp, airs_later);

    // Ignoring the last episode empties the show's pending slot.
    db.advance_pending_past_ignored(root, show, vec![e2], now)
        .await
        .unwrap();
    assert!(db.pending(root, airs_later).await.unwrap().is_empty());
}

/// Person names are stored with a country (`eng-US`), and the people list must
/// still resolve them when no display language is configured.
#[tokio::test]
async fn list_persons_resolves_names_in_the_persons_language() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("test.db");
    let db = Database::open(&path, OpenMode::Bulk, 1)?;

    // 6148257917992593152 is `eng` with country `US`.
    let c = OpenOptions::new().read_write().open(&path)?;
    c.execute(
        "INSERT INTO people (id, default_language) VALUES (1, 6148257917992593152);
         INSERT INTO person_strings (person_id, language, kind, text)
         VALUES (1, 6148257917992593152, 1, 'Ada Lovelace');",
    )?;

    let root = db.test_root().await?;
    let persons = db
        .list_persons(root, String::new(), api::PersonSort::Name, false, 0, 10)
        .await?
        .persons;
    assert_eq!(persons.len(), 1);
    assert_eq!(persons[0].name.title(), Some("Ada Lovelace"));
    Ok(())
}

/// The people list filters on any name, orders by the name a card shows or by
/// credit count, and returns one page at a time.
#[tokio::test]
async fn list_persons_filters_sorts_and_pages() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("test.db");
    let db = Database::open(&path, OpenMode::Bulk, 1)?;

    let en_us = "en-US".parse::<api::Locale>()?.to_u64() as i64;
    let fra = "fra".parse::<api::Locale>()?.to_u64() as i64;
    let und = api::Locale::UNKNOWN.to_u64() as i64;

    // 1 "ada Lovelace" (1 credit), 2 "Bob Marley" over its unknown-language
    // "Bobby" (3), 3 "Carl" (2), 4 nameless (0), 5 "Annie" with a French "Zed" (5).
    let c = OpenOptions::new().read_write().open(&path)?;
    c.execute(format!(
        "INSERT INTO people (id, default_language) VALUES (1, {en_us}), (2, {en_us}), (3, {en_us}), (4, {en_us}), (5, {en_us});
         INSERT INTO person_strings (person_id, language, kind, text) VALUES
            (1, {und}, 1, 'ada Lovelace'),
            (2, {und}, 1, 'Bobby'),
            (2, {en_us}, 1, 'Bob Marley'),
            (3, {und}, 1, 'Carl'),
            (5, {fra}, 1, 'Zed'),
            (5, {und}, 1, 'Annie');
         INSERT INTO shows (id) VALUES (1);
         INSERT INTO movies (id) VALUES (1);
         INSERT INTO show_credits (show_id, person_id, credit_type) VALUES
            (1, 1, 0), (1, 2, 0), (1, 2, 1), (1, 3, 0), (1, 5, 0), (1, 5, 1), (1, 5, 1);
         INSERT INTO movie_credits (movie_id, person_id, credit_type) VALUES
            (1, 2, 0), (1, 3, 0), (1, 5, 0), (1, 5, 1);"
    ))?;

    let root = db.test_root().await?;

    let list = async |filter: &str, sort, desc, offset, limit| -> Result<(Vec<u64>, bool)> {
        let page = db
            .list_persons(root, filter.to_owned(), sort, desc, offset, limit)
            .await?;
        let ids = page.persons.iter().map(|p| p.id.get()).collect();
        Ok((ids, page.has_more))
    };

    use api::PersonSort::{Credits, Name};

    assert_eq!(
        list("", Name, false, 0, 10).await?,
        (vec![1, 5, 2, 3, 4], false)
    );
    assert_eq!(
        list("", Name, true, 0, 10).await?,
        (vec![3, 2, 5, 1, 4], false)
    );
    assert_eq!(
        list("", Credits, true, 0, 10).await?,
        (vec![5, 2, 3, 1, 4], false)
    );
    assert_eq!(
        list("", Credits, false, 0, 10).await?,
        (vec![4, 1, 3, 2, 5], false)
    );

    assert_eq!(list("", Name, false, 0, 2).await?, (vec![1, 5], true));
    assert_eq!(list("", Name, false, 2, 2).await?, (vec![2, 3], true));
    assert_eq!(list("", Name, false, 4, 2).await?, (vec![4], false));
    assert_eq!(list("", Name, false, 5, 2).await?, (vec![], false));

    assert_eq!(list("ANN", Name, false, 0, 10).await?, (vec![5], false));
    assert_eq!(list("zed", Name, false, 0, 10).await?, (vec![5], false));
    assert_eq!(list("bobby", Credits, true, 0, 10).await?, (vec![2], false));
    assert_eq!(
        list("l", Credits, true, 0, 10).await?,
        (vec![2, 3, 1], false)
    );

    let page = db
        .list_persons(root, String::new(), Name, false, 0, 10)
        .await?
        .persons;
    let names: Vec<_> = page.iter().map(|p| p.name.title_or_any()).collect();
    assert_eq!(
        names,
        [
            Some("ada Lovelace"),
            Some("Annie"),
            Some("Bob Marley"),
            Some("Carl"),
            None
        ]
    );
    let credits: Vec<_> = page.iter().map(|p| p.credit_count).collect();
    assert_eq!(credits, [1, 5, 3, 2, 0]);
    Ok(())
}

/// The watch history lists every watch newest first, groups episodes of one
/// show watched close together, filters by kind and title, and pages by group.
#[tokio::test]
async fn list_history_groups_filters_and_pages() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("test.db");
    let db = Database::open(&path, OpenMode::Bulk, 1)?;

    let root = db.test_root().await?;
    let alice = db
        .test_user("alice", None, auth::Role::Regular, None)
        .await?;
    let (r, a) = (root.get(), alice.get());
    let und = api::Locale::UNKNOWN.to_u64() as i64;
    const H: i64 = 60 * 60 * 1000;

    // Shows 1 "Alpha" and 2 "Beta", movie 1 "Gamma". Alpha S01E01 is titled,
    // S01E03 is gone from the show.
    let c = OpenOptions::new().read_write().open(&path)?;
    c.execute(format!(
        "INSERT INTO shows (id) VALUES (1), (2);
         INSERT INTO movies (id) VALUES (1);
         INSERT INTO show_strings (show_id, language, kind, text) VALUES (1, {und}, 1, 'Alpha'), (2, {und}, 1, 'Beta');
         INSERT INTO movie_strings (movie_id, language, kind, text) VALUES (1, {und}, 1, 'Gamma');
         INSERT INTO episodes (id, show_id, season, episode) VALUES (10, 1, 1, 1), (11, 1, 1, 2);
         INSERT INTO episode_strings (episode_id, language, kind, text) VALUES (10, {und}, 1, 'Pilot');
         INSERT INTO watched_episodes (id, user_id, timestamp, show_id, season, episode) VALUES
            (1, {r}, {}, 1, 1, 1),
            (2, {r}, {}, 1, 1, 2),
            (3, {r}, {}, 1, 1, 3),
            (4, {r}, {}, 2, 1, 1),
            (5, {r}, {}, 1, 1, 1),
            (6, {r}, {}, 1, 1, 2),
            (7, {a}, {}, 1, 1, 4);
         INSERT INTO watched_movies (id, user_id, timestamp, movie_id) VALUES (1, {r}, {}, 1);",
        H,
        2 * H,
        3 * H,
        5 * H,
        6 * H,
        20 * H,
        7 * H,
        4 * H,
    ))?;

    let list = async |filter: &str, shows, movies, offset, limit| {
        let page = db
            .list_history(
                root,
                api::ListHistoryRequest {
                    filter: filter.to_owned(),
                    shows,
                    movies,
                    offset,
                    limit,
                },
            )
            .await?;

        let groups = page
            .groups
            .iter()
            .map(|g| {
                let ids = g.watches.iter().map(|w| w.id.get()).collect::<Vec<_>>();
                (g.media, ids)
            })
            .collect::<Vec<_>>();

        anyhow::Ok((groups, page.has_more))
    };

    use api::HistoryMedia::{Movie, Show};
    let alpha = Show(api::ShowId::new(1));
    let beta = Show(api::ShowId::new(2));
    let gamma = Movie(api::MovieId::new(1));

    assert_eq!(
        list("", true, true, 0, 10).await?,
        (
            vec![
                (alpha, vec![6]),
                (alpha, vec![5]),
                (beta, vec![4]),
                (gamma, vec![1]),
                (alpha, vec![3, 2, 1]),
            ],
            false
        )
    );

    assert_eq!(
        list("", true, true, 1, 2).await?,
        (vec![(alpha, vec![5]), (beta, vec![4])], true)
    );
    assert_eq!(
        list("", true, true, 3, 2).await?,
        (vec![(gamma, vec![1]), (alpha, vec![3, 2, 1])], false)
    );

    assert_eq!(
        list("", false, true, 0, 10).await?,
        (vec![(gamma, vec![1])], false)
    );

    // Without Beta in between, the rewatch joins the earlier run.
    assert_eq!(
        list("ALP", true, true, 0, 10).await?,
        (vec![(alpha, vec![6]), (alpha, vec![5, 3, 2, 1])], false)
    );
    assert_eq!(
        list("gam", true, true, 0, 10).await?,
        (vec![(gamma, vec![1])], false)
    );

    let page = db
        .list_history(
            root,
            api::ListHistoryRequest {
                filter: String::new(),
                shows: true,
                movies: true,
                offset: 4,
                limit: 1,
            },
        )
        .await?;
    let group = &page.groups[0];
    assert_eq!(group.title.as_deref(), Some("Alpha"));
    let episodes = group
        .watches
        .iter()
        .map(|w| {
            let e = w.episode.as_ref().expect("an episode");
            (e.code.to_string(), e.title.clone())
        })
        .collect::<Vec<_>>();
    assert_eq!(
        episodes,
        [
            ("S01E03".to_owned(), None),
            ("S01E02".to_owned(), None),
            ("S01E01".to_owned(), Some("Pilot".to_owned())),
        ]
    );
    Ok(())
}

/// A database that never saved release rules uses the default ones, so movie
/// releases qualify on a fresh install.
#[tokio::test]
async fn fresh_config_has_the_default_release_rules() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Database::open(dir.path().join("test.db"), OpenMode::Bulk, 1)?;

    assert_eq!(
        db.load_config().await?.release_filters,
        api::FilterRules::default_release_rules()
    );

    Ok(())
}

/// A database that never saved air-date rules uses the default one, so episodes
/// get air dates on a fresh install.
#[tokio::test]
async fn fresh_config_has_the_default_air_date_rules() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Database::open(dir.path().join("test.db"), OpenMode::Bulk, 1)?;

    assert_eq!(
        db.load_config().await?.air_date_filters,
        api::FilterRules::default_air_date_rules()
    );

    Ok(())
}

/// Two users share the catalog but each has their own tracking, watch history
/// and pending; deleting a user takes only their own rows with them.
#[tokio::test]
async fn tracking_watch_history_and_pending_are_per_user() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Database::open(dir.path().join("test.db"), OpenMode::Bulk, 1)?;

    let root = db.test_root().await?;
    let alice = db
        .test_user("alice", None, auth::Role::Regular, None)
        .await?;

    let show = api::ShowId::new(1);
    let movie = api::MovieId::new(2);
    db.create_show(show, "Show", None, "").await?;
    db.create_movie(movie, "Movie", None, "").await?;

    let season = api::SeasonNumber::from_ordinal(1);
    let e1 = api::EpisodeId::new(11);
    let e2 = api::EpisodeId::new(12);
    let now = ms(1_700_000_000_000);
    db.upsert_episode(e1, show, season, 1, None, Some(ms(1_600_000_000_000)))
        .await?;
    db.upsert_episode(e2, show, season, 2, None, Some(ms(1_600_000_100_000)))
        .await?;

    // Only root tracks the show; only alice tracks the movie.
    db.set_show_tracked(root, show, true).await?;
    db.set_movie_tracked(alice, movie, true).await?;

    let tracked = |items: Vec<api::MediaItem>| {
        items
            .into_iter()
            .filter(|i| i.tracked)
            .map(|i| i.id)
            .collect::<HashSet<_>>()
    };

    assert_eq!(
        tracked(db.media_items(root).await?),
        HashSet::from([show.get()])
    );
    assert_eq!(
        tracked(db.media_items(alice).await?),
        HashSet::from([movie.get()])
    );
    assert!(db.show_by_id(Some(root), show).await?.unwrap().tracked);
    assert!(!db.show_by_id(Some(alice), show).await?.unwrap().tracked);
    assert!(!db.movie_by_id(Some(root), movie).await?.unwrap().tracked);

    // A sync fills pending only for the users tracking the show.
    db.fill_pending_for_show(show, now).await?;
    let pending_episodes = |pending: Vec<api::Pending>| {
        pending
            .into_iter()
            .filter_map(|p| match p.info {
                api::PendingInfo::Episode { episode_id, .. } => Some(episode_id),
                api::PendingInfo::Movie { .. } => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(pending_episodes(db.pending(root, now).await?), [e1]);
    assert!(db.pending(alice, now).await?.is_empty());

    // Alice starts tracking: her own pending starts at the first episode.
    db.set_show_tracked(alice, show, true).await?;
    db.fill_pending_for_user_show(alice, show, now).await?;
    assert_eq!(pending_episodes(db.pending(alice, now).await?), [e1]);

    // Root watches E1 and moves on; alice is unaffected.
    let episode = api::WatchedKind::Episode { show, episode: e1 };
    let watched = db
        .mark_watched(
            root,
            api::WatchedId::random(),
            episode,
            MarkTime::Now,
            false,
            now,
        )
        .await?;
    crate::pending::PendingSystem::new(db.clone())
        .on_episode_watched_from(root, show, e1, now)
        .await?;

    assert_eq!(pending_episodes(db.pending(root, now).await?), [e2]);
    assert_eq!(pending_episodes(db.pending(alice, now).await?), [e1]);
    assert_eq!(db.episodes_watched(root, show).await?.len(), 1);
    assert!(db.episodes_watched(alice, show).await?.is_empty());
    assert_eq!(db.watched_for_episode(root, e1).await?.len(), 1);
    assert!(db.watched_for_episode(alice, e1).await?.is_empty());

    let counts = |episodes: Vec<api::Episode>| {
        episodes
            .into_iter()
            .map(|e| e.watched_count)
            .collect::<Vec<_>>()
    };
    assert_eq!(counts(db.episodes(root, show, season).await?), [1, 0]);
    assert_eq!(counts(db.episodes(alice, show, season).await?), [0, 0]);

    // Alice cannot remove root's watch.
    db.remove_watched(alice, watched.id).await?;
    assert_eq!(db.episodes_watched(root, show).await?.len(), 1);

    // Untracking hides the show from the user's dashboard and schedule only.
    db.set_show_tracked(alice, show, false).await?;
    assert!(db.pending(alice, now).await?.is_empty());
    assert_eq!(pending_episodes(db.pending(root, now).await?), [e2]);

    // Deleting alice removes her rows and leaves root's.
    db.auth_store().delete_user(alice).await?;
    let c = OpenOptions::new()
        .read_write()
        .open(dir.path().join("test.db"))?;
    let mut q = c.prepare(
        "SELECT (SELECT COUNT(*) FROM user_tracked_movies) + (SELECT COUNT(*) FROM pending WHERE user_id NOT IN (SELECT id FROM users))",
    )?;
    assert_eq!(q.next::<i64>()?, Some(0));
    assert_eq!(db.episodes_watched(root, show).await?.len(), 1);
    Ok(())
}

fn count(path: &Path, sql: &str) -> Result<i64> {
    let c = OpenOptions::new().read_write().open(path)?;
    let mut q = c.prepare(sql)?;
    Ok(q.next::<i64>()?.unwrap_or_default())
}

/// Preferences without rows read as the default, only non-default values are
/// stored, and rows that do not read are skipped.
#[tokio::test]
async fn preferences_default_on_missing_rows() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("test.db");
    let db = Database::open(&path, OpenMode::Bulk, 1)?;
    let root = db.test_root().await?;

    assert_eq!(
        db.load_preferences(root).await?,
        api::Preferences::default()
    );

    let preferences = api::Preferences {
        schedule_weeks: 2,
        language: api::Locale::new(api::Language::ENG, api::Country::DEFAULT),
        ..api::Preferences::default()
    };
    db.save_preferences(root, &preferences).await?;
    assert_eq!(db.load_preferences(root).await?, preferences);
    assert_eq!(count(&path, "SELECT COUNT(*) FROM user_config")?, 2);

    let c = OpenOptions::new().read_write().open(&path)?;
    c.execute(
        "INSERT INTO user_config (user_id, key, value)
         SELECT id, 'no-such-key', '1' FROM users WHERE login = 'root';
         INSERT INTO user_config (user_id, key, value)
         SELECT id, 'theme', '\"purple\"' FROM users WHERE login = 'root';",
    )?;
    assert_eq!(db.load_preferences(root).await?, preferences);

    db.save_preferences(root, &api::Preferences::default())
        .await?;
    assert_eq!(count(&path, "SELECT COUNT(*) FROM user_config")?, 0);
    Ok(())
}

/// A user's language and include-specials for a show or movie apply to that
/// user alone.
#[tokio::test]
async fn show_and_movie_preferences_are_per_user() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("test.db");
    let db = Database::open(&path, OpenMode::Bulk, 1)?;

    let root = db.test_root().await?;
    let alice = db
        .test_user("alice", None, auth::Role::Regular, None)
        .await?;

    let show = api::ShowId::new(1);
    let movie = api::MovieId::new(2);
    db.create_show(show, "Show", None, "").await?;
    db.create_movie(movie, "Movie", None, "").await?;

    let swedish = api::Locale::from_iso("sv").unwrap();
    let english = api::Locale::new(api::Language::ENG, api::Country::DEFAULT);

    db.set_show_language(root, show, swedish).await?;
    db.set_show_include_specials(root, show, IncludeSpecials::Include)
        .await?;
    db.set_movie_language(alice, movie, swedish).await?;

    let root_show = db.show_by_id(Some(root), show).await?.unwrap();
    assert_eq!(root_show.language, swedish);
    assert_eq!(root_show.include_specials, IncludeSpecials::Include);
    assert_eq!(root_show.strings.locale(), swedish);

    let alice_show = db.show_by_id(Some(alice), show).await?.unwrap();
    assert_eq!(alice_show.language, api::Locale::DEFAULT);
    assert_eq!(alice_show.include_specials, IncludeSpecials::Default);

    let shared = db.show_by_id(None, show).await?.unwrap();
    assert_eq!(shared.language, api::Locale::DEFAULT);

    assert_eq!(
        db.movie_by_id(Some(alice), movie).await?.unwrap().language,
        swedish
    );
    assert_eq!(
        db.movie_by_id(Some(root), movie).await?.unwrap().language,
        api::Locale::DEFAULT
    );

    // A user's own language applies where they picked none for the show.
    db.save_preferences(
        alice,
        &api::Preferences {
            language: english,
            ..api::Preferences::default()
        },
    )
    .await?;
    let alice_show = db.show_by_id(Some(alice), show).await?.unwrap();
    assert_eq!(alice_show.language, api::Locale::DEFAULT);
    assert_eq!(alice_show.strings.locale(), english);

    // Sync covers the languages of everyone who tracks the show or picked one.
    assert_eq!(db.show_viewer_languages(show).await?, [swedish]);
    db.set_show_tracked(alice, show, true).await?;
    assert_eq!(db.show_viewer_languages(show).await?, [swedish, english]);

    // The default removes the row.
    db.set_show_language(root, show, api::Locale::DEFAULT)
        .await?;
    assert_eq!(
        count(
            &path,
            "SELECT COUNT(*) FROM user_show_config WHERE key = 'language'"
        )?,
        0
    );
    Ok(())
}

const REMAINING_SHOW: api::ShowId = api::ShowId::new(1);

/// The show for [`mark_watched_remaining_advances_pending_like_individual_marks`]:
/// three episodes in season 1 and two in season 2.
fn remaining_episodes() -> [(api::EpisodeId, api::SeasonNumber, u32); 5] {
    let s1 = api::SeasonNumber::from_ordinal(1);
    let s2 = api::SeasonNumber::from_ordinal(2);

    [
        (api::EpisodeId::new(11), s1, 1),
        (api::EpisodeId::new(12), s1, 2),
        (api::EpisodeId::new(13), s1, 3),
        (api::EpisodeId::new(21), s2, 1),
        (api::EpisodeId::new(22), s2, 2),
    ]
}

/// With S01E01 watched and S01E02 pending, finish `season` in bulk or one
/// episode at a time as the websocket handlers do, and return the watched
/// episodes and what is pending.
async fn finish_season(
    season: api::SeasonNumber,
    bulk: bool,
) -> Result<(Vec<(api::SeasonNumber, u32)>, api::PendingBefore)> {
    let show = REMAINING_SHOW;
    let episodes = remaining_episodes();
    let now = ms(1_800_000_000_000);

    let dir = tempfile::tempdir()?;
    let db = Database::open(dir.path().join("test.db"), OpenMode::Bulk, 1)?;
    let pending = crate::pending::PendingSystem::new(db.clone());

    let root = db.test_root().await?;
    db.create_show(show, "", None, "").await?;
    db.set_show_tracked(root, show, true).await?;

    for (n, &(id, season, number)) in episodes.iter().enumerate() {
        let aired = ms(1_700_000_000_000 + n as i64 * 604_800_000);
        db.upsert_episode(id, show, season, number, None, Some(aired))
            .await?;
    }

    let kind = |episode| api::WatchedKind::Episode { show, episode };

    db.mark_watched(
        root,
        WatchedId::random(),
        kind(episodes[0].0),
        MarkTime::Now,
        false,
        now,
    )
    .await?;
    db.add_pending_episode(root, show, episodes[1].0, now)
        .await?;

    if bulk {
        if let Some(&last) = db
            .mark_watched_remaining(root, show, season, MarkTime::Now, false, now)
            .await?
            .last()
        {
            pending
                .on_episode_watched_from(root, show, last, now)
                .await?;
        }
    } else {
        let watched = db.episodes_watched(root, show).await?;

        for &(id, s, _) in &episodes {
            if s != season || watched.iter().any(|w| w.episode_id == id) {
                continue;
            }

            db.mark_watched(
                root,
                WatchedId::random(),
                kind(id),
                MarkTime::Now,
                false,
                now,
            )
            .await?;
            pending.on_episode_watched_from(root, show, id, now).await?;
        }
    }

    let mut watched = db
        .episodes_watched(root, show)
        .await?
        .into_iter()
        .map(|w| (w.season, w.number))
        .collect::<Vec<_>>();
    watched.sort();

    let pending = db.pending_before(root, kind(episodes[0].0)).await?;
    Ok((watched, pending))
}

/// Marking the rest of a season watched leaves the same watches and pending
/// episode as marking those episodes watched one by one, in order.
#[tokio::test]
async fn mark_watched_remaining_advances_pending_like_individual_marks() -> Result<()> {
    let episodes = remaining_episodes();
    let s1 = api::SeasonNumber::from_ordinal(1);
    let s2 = api::SeasonNumber::from_ordinal(2);

    // Across the season boundary: S01E02 and S01E03 get watched, S02E01 is next.
    let bulk = finish_season(s1, true).await?;
    assert_eq!(bulk, finish_season(s1, false).await?);
    assert_eq!(bulk.0, [(s1, 1), (s1, 2), (s1, 3)]);
    assert!(
        matches!(bulk.1, api::PendingBefore::Episode { episode, .. } if episode == episodes[3].0),
        "pending should advance to S02E01, got {:?}",
        bulk.1
    );

    // Finishing the last season leaves no next episode to queue.
    let bulk = finish_season(s2, true).await?;
    assert_eq!(bulk, finish_season(s2, false).await?);
    assert_eq!(bulk.0, [(s1, 1), (s2, 1), (s2, 2)]);
    assert_eq!(bulk.1, api::PendingBefore::None);

    Ok(())
}

/// The next episode in watch order follows the most recent watch in its scope,
/// so a rewatch continues in order, and the specials are kept apart from the
/// regular seasons.
#[tokio::test]
async fn next_episode_follows_the_most_recent_watch_in_scope() -> Result<()> {
    use api::EpisodeScope::{Regular, Specials};

    let dir = tempfile::tempdir()?;
    let db = Database::open(dir.path().join("test.db"), OpenMode::Bulk, 1)?;

    let root = db.test_root().await?;
    let show = api::ShowId::new(1);
    db.create_show(show, "", None, "").await?;

    let now = ms(1_800_000_000_000);
    let aired = ms(1_700_000_000_000);
    let unaired = ms(1_900_000_000_000);

    let s0 = api::SeasonNumber::Specials;
    let s1 = api::SeasonNumber::from_ordinal(1);
    let s2 = api::SeasonNumber::from_ordinal(2);

    let sp1 = api::EpisodeId::new(1);
    let sp2 = api::EpisodeId::new(2);
    let e1 = api::EpisodeId::new(11);
    let e2 = api::EpisodeId::new(12);
    let e3 = api::EpisodeId::new(13);
    let e4 = api::EpisodeId::new(21);

    for (id, season, number, aired) in [
        (sp1, s0, 1, aired),
        (sp2, s0, 2, aired),
        (e1, s1, 1, aired),
        (e2, s1, 2, aired),
        (e3, s1, 3, aired),
        (e4, s2, 1, unaired),
    ] {
        db.upsert_episode(id, show, season, number, None, Some(aired))
            .await?;
    }

    let next = |scope| db.next_episode(root, show, scope, now);
    let listed = async || -> Result<(bool, bool)> {
        let item = db
            .media_items(root)
            .await?
            .into_iter()
            .find(|m| m.kind == api::MediaKind::Shows && m.id == show.get())
            .context("show is listed")?;
        Ok((item.next_regular, item.next_specials))
    };
    let mut minute = 0;
    let mut watch = async |season, number| {
        minute += 1;
        db.insert_watched_episode(
            root,
            WatchedId::random(),
            ms(1_750_000_000_000 + minute * 60_000),
            show,
            season,
            number,
        )
        .await
    };

    // No watches: the first aired episode of each scope.
    assert_eq!(next(Regular).await?, Some(e1));
    assert_eq!(next(Specials).await?, Some(sp1));
    assert_eq!(listed().await?, (true, true));

    // Mid-season: the episode after the watch; specials are untouched.
    watch(s1, 1).await?;
    assert_eq!(next(Regular).await?, Some(e2));
    assert_eq!(next(Specials).await?, Some(sp1));

    // The next episode after S01E03 has not aired yet.
    watch(s1, 3).await?;
    assert_eq!(next(Regular).await?, None);

    // A rewatch of an earlier episode continues from it, even into an
    // episode already watched.
    watch(s1, 2).await?;
    assert_eq!(next(Regular).await?, Some(e3));

    // Watching specials leaves the regular scope alone, and the last special
    // ends that scope.
    watch(s0, 1).await?;
    assert_eq!(next(Specials).await?, Some(sp2));
    assert_eq!(next(Regular).await?, Some(e3));
    watch(s0, 2).await?;
    assert_eq!(next(Specials).await?, None);
    assert_eq!(next(Regular).await?, Some(e3));
    assert_eq!(listed().await?, (true, false));

    // Once S02E01 airs, it follows the end of season 1.
    watch(s1, 3).await?;
    assert_eq!(next(Regular).await?, None);
    assert_eq!(
        db.next_episode(root, show, Regular, unaired).await?,
        Some(e4)
    );

    assert_eq!(listed().await?, (false, false));

    Ok(())
}

/// A tracked show with the special S00E01 (id 1), S01E01 to S01E04 (11 to 14)
/// and S02E01 (21), all aired, marked as the websocket handlers do.
struct IgnoredShow {
    db: Database,
    pending: crate::pending::PendingSystem,
    root: UserId,
    clock: std::cell::Cell<i64>,
}

impl IgnoredShow {
    const ID: ShowId = ShowId::new(1);

    async fn new() -> Result<Self> {
        let db = Database::open_scratch()?;
        let root = db.test_root().await?;
        db.create_show(Self::ID, "", None, "").await?;
        db.set_show_tracked(root, Self::ID, true).await?;

        for (id, season, number) in [
            (1, 0, 1),
            (11, 1, 1),
            (12, 1, 2),
            (13, 1, 3),
            (14, 1, 4),
            (21, 2, 1),
        ] {
            let season = if season == 0 {
                SeasonNumber::Specials
            } else {
                SeasonNumber::from_ordinal(season)
            };
            let aired = Some(ms(1_600_000_000_000));
            db.upsert_episode(EpisodeId::new(id), Self::ID, season, number, None, aired)
                .await?;
        }

        Ok(Self {
            pending: crate::pending::PendingSystem::new(db.clone()),
            db,
            root,
            clock: std::cell::Cell::new(1_700_000_000_000),
        })
    }

    fn now(&self) -> Timestamp {
        self.clock.set(self.clock.get() + 60_000);
        ms(self.clock.get())
    }

    async fn mark(&self, episode: u64, ignored: bool) -> Result<api::Watched> {
        let now = self.now();
        let episode = EpisodeId::new(episode);
        let kind = WatchedKind::Episode {
            show: Self::ID,
            episode,
        };
        let id = WatchedId::random();
        let watched = self
            .db
            .mark_watched(self.root, id, kind, MarkTime::Now, ignored, now)
            .await?;

        if ignored {
            self.pending
                .on_episodes_ignored(self.root, Self::ID, vec![episode], now)
                .await?;
        } else {
            self.pending
                .on_episode_watched_from(self.root, Self::ID, episode, now)
                .await?;
        }

        Ok(watched)
    }

    async fn watch(&self, episode: u64) -> Result<api::Watched> {
        self.mark(episode, false).await
    }

    async fn ignore(&self, episode: u64) -> Result<api::Watched> {
        self.mark(episode, true).await
    }

    async fn ignore_remaining(&self, season: u32) -> Result<()> {
        let now = self.now();
        let season = SeasonNumber::from_ordinal(season);
        let marked = self
            .db
            .mark_watched_remaining(self.root, Self::ID, season, MarkTime::Now, true, now)
            .await?;
        self.pending
            .on_episodes_ignored(self.root, Self::ID, marked, now)
            .await
    }

    async fn choose(&self, episode: u64) -> Result<()> {
        self.db
            .add_pending_episode(self.root, Self::ID, EpisodeId::new(episode), self.now())
            .await
    }

    async fn pending(&self) -> Result<Option<u64>> {
        let kind = WatchedKind::Episode {
            show: Self::ID,
            episode: EpisodeId::new(0),
        };

        Ok(match self.db.pending_before(self.root, kind).await? {
            api::PendingBefore::Episode { episode, .. } => Some(episode.get()),
            _ => None,
        })
    }

    async fn next(&self, scope: api::EpisodeScope) -> Result<Option<u64>> {
        let next = self
            .db
            .next_episode(self.root, Self::ID, scope, self.now())
            .await?;
        Ok(next.map(|id| id.get()))
    }

    async fn item(&self) -> Result<api::MediaItem> {
        self.db
            .media_items(self.root)
            .await?
            .into_iter()
            .find(|m| m.kind == api::MediaKind::Shows)
            .context("the show")
    }
}

/// Ignoring moves pending only off the ignored episode: past everything with
/// an entry, or in a rewatch only past what is ignored.
#[tokio::test]
async fn ignoring_moves_pending_off_the_ignored_episode() -> Result<()> {
    let s = IgnoredShow::new().await?;

    // Ignoring with nothing pending queues nothing.
    s.ignore(1).await?;
    assert_eq!(s.pending().await?, None);

    s.watch(12).await?;
    s.choose(11).await?;

    // Another episode, here S01E03, leaves pending alone.
    s.ignore(13).await?;
    assert_eq!(s.pending().await?, Some(11));

    // S01E02 is watched and S01E03 ignored, so S01E04 is the next without one.
    s.ignore(11).await?;
    assert_eq!(s.pending().await?, Some(14));

    // A rewatch goes on to episodes already watched, but not to ignored ones.
    let s = IgnoredShow::new().await?;
    for episode in [11, 12, 13, 14] {
        s.watch(episode).await?;
    }
    s.ignore(12).await?;
    assert_eq!(s.pending().await?, Some(21));
    s.choose(11).await?;
    s.ignore(11).await?;
    assert_eq!(s.pending().await?, Some(13));

    // With none left, pending is cleared.
    s.choose(21).await?;
    s.ignore(21).await?;
    assert_eq!(s.pending().await?, None);
    Ok(())
}

/// Ignoring the rest of a season moves pending only when it was in there.
#[tokio::test]
async fn ignoring_remaining_moves_pending_out_of_the_season() -> Result<()> {
    let s = IgnoredShow::new().await?;
    s.watch(11).await?;
    s.ignore_remaining(2).await?;
    assert_eq!(s.pending().await?, Some(12));
    s.ignore_remaining(1).await?;
    assert_eq!(s.pending().await?, None);

    let s = IgnoredShow::new().await?;
    s.watch(11).await?;
    s.ignore_remaining(1).await?;
    assert_eq!(s.pending().await?, Some(21));

    let watched = s.db.episodes_watched(s.root, IgnoredShow::ID).await?;
    let mut watched = watched
        .iter()
        .map(|w| (w.episode_id.get(), w.ignored))
        .collect::<Vec<_>>();
    watched.sort();
    assert_eq!(watched, [(11, false), (12, true), (13, true), (14, true)]);

    // A pending rewatch of S01E01 is not among the remaining episodes.
    let s = IgnoredShow::new().await?;
    s.watch(11).await?;
    s.choose(11).await?;
    s.ignore_remaining(1).await?;
    assert_eq!(s.pending().await?, Some(11));
    Ok(())
}

/// An ignored episode is never picked automatically, even when it has been
/// watched too, but can be chosen by hand.
#[tokio::test]
async fn ignored_episodes_are_never_picked() -> Result<()> {
    use api::EpisodeScope::{Regular, Specials};

    let s = IgnoredShow::new().await?;
    s.ignore(11).await?;
    s.db.fill_pending_for_show(IgnoredShow::ID, s.now()).await?;
    assert_eq!(s.pending().await?, Some(12));
    assert_eq!(s.next(Regular).await?, Some(12));

    s.choose(11).await?;
    assert_eq!(s.pending().await?, Some(11));

    // Marking watched passes over ignored episodes.
    s.watch(13).await?;
    s.ignore(13).await?;
    s.watch(12).await?;
    assert_eq!(s.pending().await?, Some(14));
    assert_eq!(s.next(Regular).await?, Some(14));

    // The order follows the last real watch, not a later ignored entry.
    s.ignore(21).await?;
    assert_eq!(s.next(Regular).await?, Some(14));

    assert_eq!(s.next(Specials).await?, Some(1));
    s.ignore(1).await?;
    assert_eq!(s.next(Specials).await?, None);
    Ok(())
}

#[cfg(feature = "import")]
#[tokio::test]
async fn import_fills_pending_past_ignored_episodes() -> Result<()> {
    let s = IgnoredShow::new().await?;
    s.ignore(1).await?;
    s.ignore(11).await?;
    s.db.fill_pending_for_show_import(s.root, IgnoredShow::ID)
        .await?;
    assert_eq!(s.pending().await?, Some(12));
    Ok(())
}

/// Ignored episodes count as watched in progress but not as the last watch.
#[tokio::test]
async fn ignored_episodes_count_as_seen() -> Result<()> {
    let s = IgnoredShow::new().await?;
    s.ignore(11).await?;

    let item = s.item().await?;
    assert_eq!((item.unwatched_episodes, item.last_watched_at), (4, None));

    let watched = s.watch(12).await?;
    s.ignore(13).await?;

    let item = s.item().await?;
    assert_eq!(
        (item.unwatched_episodes, item.last_watched_at),
        (2, Some(watched.timestamp))
    );

    s.db.transaction(|s| {
        s.upsert_season(IgnoredShow::ID, SeasonNumber::from_ordinal(1), None)?;
        Ok(())
    })
    .await?;
    let seasons = s.db.seasons(Some(s.root), IgnoredShow::ID).await?;
    let s1 = seasons
        .iter()
        .find(|s| s.season == SeasonNumber::from_ordinal(1));
    assert_eq!(s1.map(|s| s.watched_count), Some(3));
    Ok(())
}

/// Switching an entry keeps its time and pending; moving one keeps its flag,
/// also once orphaned; removing works as for a watch. Movies and other users'
/// entries cannot be ignored.
#[tokio::test]
async fn ignored_entries_switch_move_and_remove() -> Result<()> {
    let s = IgnoredShow::new().await?;
    let (db, root, show) = (&s.db, s.root, IgnoredShow::ID);
    let entry = s.watch(11).await?;
    assert!(!entry.ignored);
    s.choose(11).await?;

    let alice = db
        .test_user("alice", None, auth::Role::Regular, None)
        .await?;
    db.set_watched_ignored(alice, entry.id, true).await?;
    let list = async |episode| -> Result<Vec<(Timestamp, bool)>> {
        let watched = db
            .watched_for_episode(root, EpisodeId::new(episode))
            .await?;
        Ok(watched.iter().map(|w| (w.timestamp, w.ignored)).collect())
    };
    assert_eq!(list(11).await?, [(entry.timestamp, false)]);

    db.set_watched_ignored(root, entry.id, true).await?;
    assert_eq!(list(11).await?, [(entry.timestamp, true)]);
    assert_eq!(s.pending().await?, Some(11));

    let s1 = SeasonNumber::from_ordinal(1);
    db.move_watched_episode(root, entry.id, s1, 2).await?;
    assert_eq!(list(12).await?, [(entry.timestamp, true)]);

    db.move_watched_episode(root, entry.id, s1, 99).await?;
    let orphaned = db.orphaned_for_show(root, show).await?;
    assert_eq!(
        orphaned.iter().map(|w| w.ignored).collect::<Vec<_>>(),
        [true]
    );

    db.move_watched_episode(root, entry.id, s1, 1).await?;
    db.set_watched_ignored(root, entry.id, false).await?;
    assert_eq!(list(11).await?, [(entry.timestamp, false)]);

    let ignored = s.ignore(13).await?;
    assert!(ignored.ignored);
    db.remove_watched(root, ignored.id).await?;
    assert!(list(13).await?.is_empty());

    let movie = MovieId::new(1);
    db.create_movie(movie, "", None, "").await?;
    let kind = WatchedKind::Movie { movie };
    let id = WatchedId::random();
    assert!(
        db.mark_watched(root, id, kind, MarkTime::Now, true, s.now())
            .await
            .is_err()
    );
    assert!(db.watched_for_movie(root, movie).await?.is_empty());
    Ok(())
}

/// A run in the history holds only watched or only ignored entries.
#[tokio::test]
async fn history_runs_never_mix_ignored_and_watched() -> Result<()> {
    let s = IgnoredShow::new().await?;
    s.watch(11).await?;
    s.ignore(12).await?;
    s.ignore(13).await?;
    s.watch(14).await?;

    let req = api::ListHistoryRequest {
        filter: String::new(),
        shows: true,
        movies: true,
        offset: 0,
        limit: 10,
    };
    let groups = s.db.list_history(s.root, req).await?.groups;
    let runs = groups
        .iter()
        .map(|g| g.watches.iter().map(|w| w.ignored).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    assert_eq!(runs, [vec![false], vec![true, true], vec![false]]);
    Ok(())
}

/// 2026-12-07-ignored-episodes.sql leaves existing entries watched and gives
/// the schema a fresh database has.
#[test]
fn migration_keeps_existing_entries_watched() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("old.db");
    let fresh = dir.path().join("fresh.db");

    drop(before_yew_auth_db(&path)?);
    drop(Database::open(&path, OpenMode::Bulk, 1)?);
    drop(Database::open(&fresh, OpenMode::Bulk, 1)?);

    let c = OpenOptions::new().read_write().open(&path)?;
    let fresh = OpenOptions::new().read_write().open(&fresh)?;
    assert_eq!(schema(&c)?, schema(&fresh)?);
    assert_eq!(
        texts(
            &c,
            "SELECT id || ' ' || timestamp || ' ' || ignored FROM watched_episodes"
        )?,
        ["10 5 0"]
    );
    Ok(())
}

/// The base schema of databases created before users, frozen.
const BEFORE_USERS_SCHEMA: &str = include_str!("testdata/2026-06-05-before-users.sql");

/// The base schema of databases created before 2026-10-15-yew-auth.sql,
/// frozen.
const BEFORE_YEW_AUTH_SCHEMA: &str = include_str!("testdata/2026-06-05-before-yew-auth.sql");

/// The base schema of databases created before strings of unknown language,
/// frozen.
const BEFORE_UNKNOWN_LANGUAGE_SCHEMA: &str =
    include_str!("testdata/2026-06-05-before-unknown-language.sql");

/// One text column of every row `sql` returns.
fn texts(c: &sqll::Connection, sql: &str) -> Result<Vec<String>> {
    let mut q = c.prepare(sql)?;
    let mut out = Vec::new();

    while let Some(text) = q.next::<String>()? {
        out.push(text);
    }

    Ok(out)
}

/// Tables, columns, indexes, foreign keys and normalized SQL of a schema, one
/// line each, ignoring the order objects were created in.
fn schema(c: &sqll::Connection) -> Result<Vec<String>> {
    const OBJECTS: &str =
        "SELECT name, type, tbl_name, sql FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'";

    let mut out = Vec::new();

    out.extend(texts(
        c,
        &format!(
            "SELECT m.name || '.' || p.cid || ' ' || p.name || ' ' || p.type || ' notnull=' || p.\"notnull\" || ' default=' || coalesce(p.dflt_value, 'NULL') || ' pk=' || p.pk
            FROM ({OBJECTS}) m JOIN pragma_table_info(m.name) p WHERE m.type = 'table'"
        ),
    )?);

    out.extend(texts(
        c,
        &format!(
            "SELECT m.name || ' index ' || l.name || ' unique=' || l.\"unique\" || ' partial=' || l.partial || ' (' || (SELECT group_concat(coalesce(i.name, '<expr>'), ', ' ORDER BY i.seqno) FROM pragma_index_info(l.name) i) || ')'
            FROM ({OBJECTS}) m JOIN pragma_index_list(m.name) l WHERE m.type = 'table'"
        ),
    )?);

    out.extend(texts(
        c,
        &format!(
            "SELECT m.name || ' fk ' || f.\"from\" || ' -> ' || f.\"table\" || '.' || coalesce(f.\"to\", '<pk>') || ' on delete ' || f.on_delete
            FROM ({OBJECTS}) m JOIN pragma_foreign_key_list(m.name) f WHERE m.type = 'table'"
        ),
    )?);

    // Renames and dropped columns rewrite stored SQL, so compare it with
    // quoting and whitespace removed.
    out.extend(texts(
        c,
        &format!(
            "SELECT type || ' ' || name || ' on ' || tbl_name || ': ' || coalesce(sql, '') FROM ({OBJECTS})"
        ),
    )?
    .into_iter()
    .map(|line| {
        line.replace('"', "")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .replace("( ", "(")
            .replace(" )", ")")
            .replace(" ,", ",")
    }));

    out.sort();
    Ok(out)
}

/// A database created before users, with its base schema recorded as applied.
fn before_users_db(path: &Path) -> Result<sqll::Connection> {
    let c = OpenOptions::new().read_write().create().open(path)?;

    c.execute(BEFORE_USERS_SCHEMA)?;
    c.execute(MIGRATIONS_INIT)?;
    c.execute(
        "INSERT INTO migrations (id, applied_at) VALUES ('2026-06-05.sql', '2026-06-05T00:00:00Z')",
    )?;
    Ok(c)
}

/// A migration that fails partway leaves none of its changes and is not
/// recorded, so it applies cleanly once the cause is gone; the migrations
/// before it stay applied.
#[test]
fn failed_migration_is_rolled_back() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("test.db");

    // Makes 2026-10-02-user-preferences.sql fail at its second CREATE TABLE.
    before_users_db(&path)?.execute("CREATE TABLE user_show_config (x)")?;

    assert!(Database::open(&path, OpenMode::Normal, 1).is_err());

    let c = OpenOptions::new().read_write().open(&path)?;

    assert_eq!(
        texts(&c, "SELECT id FROM migrations ORDER BY id")?,
        [
            "2026-06-05.sql",
            "2026-10-01-users.sql",
            "2026-10-01-watch-history-per-user.sql"
        ]
    );
    assert_eq!(
        texts(
            &c,
            "SELECT name FROM sqlite_master WHERE name = 'user_config'"
        )?,
        Vec::<String>::new()
    );
    assert_eq!(
        texts(
            &c,
            "SELECT name FROM pragma_table_info('shows') WHERE name = 'language'"
        )?,
        ["language"]
    );

    c.execute("DROP TABLE user_show_config")?;
    drop(c);

    drop(Database::open(&path, OpenMode::Normal, 1)?);
    Ok(())
}

/// A database whose base schema fails to apply is left with nothing but an
/// empty migrations table, so the next open builds it from the base again.
#[test]
fn failed_base_schema_leaves_the_database_empty() -> Result<()> {
    let c = OpenOptions::new().read_write().create().open_in_memory()?;

    // Takes a name the base schema creates.
    c.execute("CREATE VIEW shows AS SELECT 1")?;

    assert!(do_migrations(&c).is_err());
    assert_eq!(
        texts(&c, "SELECT name FROM sqlite_master WHERE type = 'table'")?,
        ["migrations"]
    );
    assert_eq!(
        texts(&c, "SELECT id FROM migrations")?,
        Vec::<String>::new()
    );

    c.execute("DROP VIEW shows")?;
    do_migrations(&c)?;

    let mut ids: Vec<String> = Migrations::iter().map(|id| id.to_string()).collect();
    ids.sort();
    assert_eq!(texts(&c, "SELECT id FROM migrations ORDER BY id")?, ids);
    Ok(())
}

/// A database created before users migrates to exactly the schema a fresh one
/// gets, with its tracking, watch history, pending and preferences handed to
/// root.
#[test]
fn migrations_convert_a_database_from_before_users() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let old = dir.path().join("old.db");
    let fresh = dir.path().join("fresh.db");

    let en_us = api::Locale::from_iso("en-US").context("en-US")?;
    let sv = api::Locale::from_iso("sv").context("sv")?;

    {
        let c = before_users_db(&old)?;

        c.execute(format!(
            "INSERT INTO shows (id, tracked, language, include_specials) VALUES
                (1, 1, {en_us}, 1),
                (2, 0, 0, NULL);
            INSERT INTO movies (id, tracked, language) VALUES
                (10, 1, {sv}),
                (11, 0, 0);
            INSERT INTO episodes (id, show_id, season, episode) VALUES (100, 1, 1, 1);
            INSERT INTO watched_episodes (id, timestamp, show_id, season, episode) VALUES (1000, 5, 1, 1, 1);
            INSERT INTO watched_movies (id, timestamp, movie_id) VALUES (1001, 6, 10);
            INSERT INTO pending (id, timestamp, show_id, episode_id, movie_id) VALUES
                (2000, 7, 1, 100, NULL),
                (2001, 8, NULL, NULL, 10);
            INSERT INTO config (key, value) VALUES
                ('theme', 'light'),
                ('dashboard_page', '7'),
                ('dashboard_lookahead', '86400000'),
                ('schedule_weeks', 'many'),
                ('timezone', 'Europe/Stockholm'),
                ('language', 'sv'),
                ('include_specials', 'true'),
                ('tvdb_api_key', 'key');",
            en_us = en_us.to_u64(),
            sv = sv.to_u64(),
        ))?;
    }

    drop(Database::open(&old, OpenMode::Bulk, 1)?);
    drop(Database::open(&fresh, OpenMode::Bulk, 1)?);

    let old = OpenOptions::new().read_write().open(&old)?;
    let fresh = OpenOptions::new().read_write().open(&fresh)?;

    assert_eq!(schema(&old)?, schema(&fresh)?);
    assert_eq!(
        texts(&old, "SELECT id FROM migrations ORDER BY id")?,
        texts(&fresh, "SELECT id FROM migrations ORDER BY id")?
    );

    assert_eq!(
        texts(&old, "SELECT login || ' ' || role FROM users")?,
        ["root admin"]
    );
    let root = "(SELECT id FROM users WHERE login = 'root')";

    let rows = |sql: &str| texts(&old, &sql.replace("$root", root));

    assert_eq!(
        rows("SELECT CAST(show_id AS TEXT) FROM user_tracked_shows WHERE user_id = $root")?,
        ["1"]
    );
    assert_eq!(
        rows("SELECT CAST(movie_id AS TEXT) FROM user_tracked_movies WHERE user_id = $root")?,
        ["10"]
    );
    assert_eq!(
        rows(
            "SELECT id || ' ' || timestamp || ' ' || show_id || ' ' || season || ' ' || episode FROM watched_episodes WHERE user_id = $root"
        )?,
        ["1000 5 1 1 1"]
    );
    assert_eq!(
        rows(
            "SELECT id || ' ' || timestamp || ' ' || movie_id FROM watched_movies WHERE user_id = $root"
        )?,
        ["1001 6 10"]
    );
    assert_eq!(
        rows("SELECT id || ' ' || timestamp FROM pending WHERE user_id = $root ORDER BY id")?,
        ["2000 7", "2001 8"]
    );
    assert_eq!(
        rows("SELECT key || '=' || value FROM user_config WHERE user_id = $root ORDER BY key")?,
        [
            "dashboard-page=7",
            "include-specials=true",
            "language=\"sv\"",
            "theme=\"light\"",
            "timezone=\"Europe/Stockholm\"",
        ]
    );
    assert_eq!(
        rows(
            "SELECT show_id || ' ' || key FROM user_show_config WHERE user_id = $root ORDER BY show_id, key"
        )?,
        ["1 include-specials", "1 language"]
    );
    assert_eq!(
        rows("SELECT value FROM user_show_config WHERE key = 'include-specials'")?,
        ["true"]
    );

    let language = |sql: &str| -> Result<Vec<Option<api::Locale>>> {
        Ok(rows(sql)?
            .iter()
            .map(|json| api::Locale::from_json(json))
            .collect())
    };

    assert_eq!(
        language("SELECT value FROM user_show_config WHERE key = 'language'")?,
        [Some(en_us)]
    );
    assert_eq!(
        rows("SELECT movie_id || ' ' || key FROM user_movie_config WHERE user_id = $root")?,
        ["10 language"]
    );
    assert_eq!(
        language("SELECT value FROM user_movie_config WHERE key = 'language'")?,
        [Some(sv)]
    );
    assert_eq!(
        rows("SELECT key FROM config ORDER BY key")?,
        ["tvdb_api_key"]
    );
    Ok(())
}

/// A database created before strings of unknown language, with every migration
/// up to then recorded as applied.
fn before_unknown_language_db(path: &Path) -> Result<sqll::Connection> {
    let c = OpenOptions::new().read_write().create().open(path)?;

    c.execute(BEFORE_UNKNOWN_LANGUAGE_SCHEMA)?;
    c.execute(MIGRATIONS_INIT)?;
    c.execute(
        "INSERT INTO migrations (id, applied_at) VALUES
            ('2026-06-05.sql', '2026-06-05T00:00:00Z'),
            ('2026-10-01-users.sql', '2026-10-01T00:00:00Z'),
            ('2026-10-01-watch-history-per-user.sql', '2026-10-01T00:00:00Z'),
            ('2026-10-02-user-preferences.sql', '2026-10-02T00:00:00Z'),
            ('2026-10-08-xem-numbering.sql', '2026-10-08T00:00:00Z'),
            ('2026-10-08-xem.sql', '2026-10-08T00:00:00Z')",
    )?;
    Ok(c)
}

/// A database from before strings of unknown language migrates to exactly the
/// schema a fresh one gets. Character and person names identical in every
/// locale collapse into one string of unknown language, names that differ keep
/// their locales, and the plain department and job columns become strings of
/// unknown language.
#[tokio::test]
async fn migrations_store_untranslated_strings_in_unknown_language() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let old = dir.path().join("old.db");
    let fresh = dir.path().join("fresh.db");

    let en_us = api::Locale::from_iso("en-US").context("en-US")?;
    let sv = api::Locale::from_iso("sv").context("sv")?;
    let ru = api::Locale::from_iso("ru").context("ru")?;

    {
        let c = before_unknown_language_db(&old)?;

        c.execute(format!(
            "INSERT INTO shows (id, default_language) VALUES (1, {en_us});
            INSERT INTO movies (id) VALUES (2);
            INSERT INTO people (id, department, default_language) VALUES
                (10, 'Acting', {en_us}),
                (11, NULL, {en_us});
            INSERT INTO person_strings (person_id, language, kind, text) VALUES
                (10, {en_us}, 1, 'Ada Lovelace'),
                (10, {sv}, 1, 'Ada Lovelace'),
                (10, {en_us}, 2, 'Bio'),
                (10, {sv}, 2, 'Bio'),
                (11, {en_us}, 1, 'Anton Chekhov'),
                (11, {ru}, 1, 'Антон Чехов');
            INSERT INTO show_credits (id, show_id, person_id, credit_type, department, job) VALUES
                (100, 1, 10, 1, NULL, NULL),
                (101, 1, 11, 2, 'Writing', 'Writer'),
                (102, 1, 11, 1, NULL, NULL);
            INSERT INTO show_credit_strings (credit_id, language, kind, text) VALUES
                (100, {en_us}, 3, 'Ada'),
                (100, {sv}, 3, 'Ada'),
                (102, {en_us}, 3, 'The Doctor'),
                (102, {sv}, 3, 'Doktorn');
            INSERT INTO movie_credits (id, movie_id, person_id, credit_type, department, job) VALUES
                (200, 2, 10, 1, '', NULL),
                (201, 2, 11, 2, 'Directing', 'Director');
            INSERT INTO movie_credit_strings (credit_id, language, kind, text) VALUES
                (200, {sv}, 3, 'Ada');",
            en_us = en_us.to_u64(),
            sv = sv.to_u64(),
            ru = ru.to_u64(),
        ))?;
    }

    drop(Database::open(&fresh, OpenMode::Bulk, 1)?);
    let db = Database::open(&old, OpenMode::Bulk, 1)?;

    {
        let old = OpenOptions::new().read_write().open(&old)?;
        let fresh = OpenOptions::new().read_write().open(&fresh)?;

        assert_eq!(schema(&old)?, schema(&fresh)?);
        assert_eq!(
            texts(&old, "SELECT id FROM migrations ORDER BY id")?,
            texts(&fresh, "SELECT id FROM migrations ORDER BY id")?
        );

        let strings = |table: &str, owner: &str| -> Result<Vec<String>> {
            let rows = texts(
                &old,
                &format!(
                    "SELECT {owner} || ' ' || language || ' ' || kind || ' ' || text FROM {table}"
                ),
            )?;

            // Name the locales so a failure reads.
            let mut rows = rows
                .into_iter()
                .map(|row| {
                    let mut parts = row.splitn(4, ' ');
                    let owner = parts.next().unwrap_or_default();
                    let locale = parts
                        .next()
                        .and_then(|n| n.parse::<i64>().ok())
                        .map(|n| api::Locale::from_u64(n.cast_unsigned()).to_string())
                        .unwrap_or_default();
                    let rest = parts.collect::<Vec<_>>().join(" ");
                    format!("{owner} {locale} {rest}")
                })
                .collect::<Vec<_>>();
            rows.sort();
            Ok(rows)
        };

        assert_eq!(
            strings("show_credit_strings", "credit_id")?,
            [
                "100 und 3 Ada",
                "101 und 4 Writer",
                "101 und 5 Writing",
                "102 en-US 3 The Doctor",
                "102 sv 3 Doktorn",
            ]
        );
        assert_eq!(
            strings("movie_credit_strings", "credit_id")?,
            ["200 und 3 Ada", "201 und 4 Director", "201 und 5 Directing",]
        );
        assert_eq!(
            strings("person_strings", "person_id")?,
            [
                "10 en-US 2 Bio",
                "10 sv 2 Bio",
                "10 und 1 Ada Lovelace",
                "10 und 5 Acting",
                "11 en-US 1 Anton Chekhov",
                "11 ru 1 Антон Чехов",
            ]
        );
    }

    // Strings of unknown language resolve in any display language, here en-US.
    let root = db.default_owner().await?;
    let credits = db.list_show_credits(root, api::ShowId::new(1)).await?;
    let roles = credits
        .iter()
        .map(|c| {
            (
                c.name.title(),
                c.role.character(),
                c.role.job(),
                c.role.department(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        roles,
        [
            (Some("Ada Lovelace"), Some("Ada"), None, None),
            (Some("Anton Chekhov"), Some("The Doctor"), None, None),
            (Some("Anton Chekhov"), None, Some("Writer"), Some("Writing")),
        ]
    );

    let person = db
        .person_by_id(Some(root), api::PersonId::new(10))
        .await?
        .context("person")?;
    assert_eq!(person.name.title(), Some("Ada Lovelace"));
    assert_eq!(person.department.department(), Some("Acting"));
    Ok(())
}

/// A stored integer that is not a valid code is rejected instead of producing
/// a `Language` or `Country`.
#[test]
fn invalid_stored_language_and_country_are_rejected() -> Result<()> {
    let c = OpenOptions::new().read_write().create().open_in_memory()?;

    let read = |sql: &str| -> (
        sqll::Result<Option<api::Language>>,
        sqll::Result<Option<api::Country>>,
    ) {
        let language = c.prepare(sql).and_then(|mut q| q.next::<api::Language>());
        let country = c.prepare(sql).and_then(|mut q| q.next::<api::Country>());
        (language, country)
    };

    for value in [
        0xFFFF_FFFFi64,
        0xC328_0000,
        -1,
        1 << 32,
        0x6500_6700,
        0x4500_4700,
    ] {
        let (language, country) = read(&format!("SELECT {value}"));
        assert!(language.is_err(), "language {value:#x} was accepted");
        assert!(country.is_err(), "country {value:#x} was accepted");
    }

    let upper_eng = i64::from(u32::from_be_bytes(*b"ENG\0"));
    assert!(read(&format!("SELECT {upper_eng}")).0.is_err());
    let lower_us = i64::from(u32::from_be_bytes(*b"us\0\0"));
    assert!(read(&format!("SELECT {lower_us}")).1.is_err());

    // Well-formed codes missing from the iso tables still read.
    let zzz = i64::from(u32::from_be_bytes(*b"zzz\0"));
    let language = read(&format!("SELECT {zzz}")).0?.context("zzz")?;
    assert_eq!(language.to_raw(), *b"zzz\0");
    let zz = i64::from(u32::from_be_bytes(*b"ZZ\0\0"));
    let country = read(&format!("SELECT {zz}")).1?.context("ZZ")?;
    assert_eq!(country.to_raw(), *b"ZZ\0\0");

    let (language, country) = read("SELECT 0");
    assert_eq!(language?, Some(api::Language::DEFAULT));
    assert_eq!(country?, Some(api::Country::DEFAULT));

    let eng = i64::from(u32::from_be_bytes(api::Language::ENG.to_raw()));
    assert_eq!(read(&format!("SELECT {eng}")).0?, Some(api::Language::ENG));

    let us = i64::from(u32::from_be_bytes(api::Country::US.to_raw()));
    assert_eq!(read(&format!("SELECT {us}")).1?, Some(api::Country::US));
    Ok(())
}

#[test]
fn date_round_trips_through_yyyymmdd_integer() -> Result<()> {
    let c = OpenOptions::new().read_write().open_in_memory()?;

    for (year, month, day, n) in [
        (2026, 1, 5, 20260105),
        (2024, 2, 29, 20240229),
        (2026, 12, 31, 20261231),
        (999, 7, 4, 9990704),
    ] {
        let date = api::Date::new(year, month, day).unwrap();

        let mut q = c.prepare("SELECT ?")?;
        q.bind((date,))?;
        assert_eq!(q.next::<i64>()?, Some(n));

        let mut q = c.prepare("SELECT ?")?;
        q.bind(n)?;
        assert_eq!(q.next::<api::Date>()?, Some(date));
    }

    for n in [20260230_i64, 20261301, 20260100, 0] {
        let mut q = c.prepare("SELECT ?")?;
        q.bind(n)?;
        assert!(q.next::<api::Date>().is_err(), "{n} is not a valid date");
    }

    Ok(())
}

/// The schedule covers `[start-of-day, start-of-day + days)` in the caller's timezone,
/// groups episodes per show per local day, merges movies into the same days, and only
/// includes what the user tracks.
#[tokio::test]
async fn schedule_groups_by_local_day_and_respects_window() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Database::open(dir.path().join("test.db"), OpenMode::Bulk, 1)?;
    let root = db.test_root().await?;

    let tracked = api::ShowId::new(1);
    let untracked = api::ShowId::new(2);
    db.create_show(tracked, "Tracked", None, "").await?;
    db.create_show(untracked, "Untracked", None, "").await?;
    db.set_show_tracked(root, tracked, true).await?;

    let season = api::SeasonNumber::from_ordinal(1);
    let tz = api::TimeZone::get("Asia/Tokyo").unwrap();
    let local = |s: &str| -> Timestamp {
        Timestamp::from_jiff(
            s.parse::<jiff::civil::DateTime>()
                .unwrap()
                .to_zoned_datetime(jiff::tz::TimeZone::get("Asia/Tokyo").unwrap())
                .unwrap()
                .timestamp(),
        )
    };

    // Today is 2026-06-15 in Tokyo (2026-06-14 22:00 UTC is already the 15th there).
    let now = local("2026-06-15T07:00:00");
    let info = api::TimeInfo::new(tz, now);

    let episodes = [
        // Before today's midnight: out of the window.
        (1, tracked, 1, "2026-06-14T23:59:59"),
        (2, tracked, 2, "2026-06-15T00:00:01"),
        (3, tracked, 3, "2026-06-15T00:30:00"),
        (4, tracked, 4, "2026-06-15T20:00:00"),
        (5, tracked, 5, "2026-06-16T09:00:00"),
        (6, tracked, 6, "2026-06-16T23:59:59"),
        (7, tracked, 7, "2026-06-17T00:00:01"),
        (8, untracked, 1, "2026-06-15T12:00:00"),
        // Exactly the first midnight is in the window, exactly the end midnight is not.
        (9, tracked, 8, "2026-06-15T00:00:00"),
        (10, tracked, 9, "2026-06-17T00:00:00"),
    ];

    for (id, show, number, aired) in episodes {
        db.upsert_episode(
            api::EpisodeId::new(id),
            show,
            season,
            number,
            None,
            Some(local(aired)),
        )
        .await?;
    }

    let movie = api::MovieId::new(1);
    db.create_movie(movie, "Movie", Some(local("2026-06-16T21:00:00")), "")
        .await?;
    db.set_movie_tracked(root, movie, true).await?;

    let movie_only = api::MovieId::new(2);
    db.create_movie(movie_only, "Later", Some(local("2026-06-16T22:00:00")), "")
        .await?;
    db.set_movie_tracked(root, movie_only, true).await?;

    for (id, released) in [(4, "2026-06-15T00:00:00"), (5, "2026-06-17T00:00:00")] {
        let id = api::MovieId::new(id);
        db.create_movie(id, "Edge", Some(local(released)), "")
            .await?;
        db.set_movie_tracked(root, id, true).await?;
    }

    let untracked_movie = api::MovieId::new(3);
    db.create_movie(
        untracked_movie,
        "Nope",
        Some(local("2026-06-16T10:00:00")),
        "",
    )
    .await?;

    let days = db.schedule(root, 0, 2, info.clone()).await?;

    let summary: Vec<_> = days
        .iter()
        .map(|d| {
            (
                d.date,
                d.shows
                    .iter()
                    .map(|s| {
                        (
                            s.show_id,
                            s.episodes.iter().map(|e| e.episode).collect::<Vec<_>>(),
                        )
                    })
                    .collect::<Vec<_>>(),
                d.movies.iter().map(|m| m.movie_id).collect::<Vec<_>>(),
            )
        })
        .collect();

    assert_eq!(
        summary,
        vec![
            (
                api::Date::new(2026, 6, 15).unwrap(),
                vec![(tracked, vec![8, 2, 3, 4])],
                vec![api::MovieId::new(4)]
            ),
            (
                api::Date::new(2026, 6, 16).unwrap(),
                vec![(tracked, vec![5, 6])],
                vec![movie, movie_only]
            ),
        ]
    );
    assert_eq!(days[0].shows[0].show_title, "Tracked");

    // A negative offset looks backwards, and a window with no entries is empty.
    let past = db.schedule(root, -1, 1, info.clone()).await?;
    assert_eq!(past.len(), 1);
    assert_eq!(past[0].date, api::Date::new(2026, 6, 14).unwrap());
    assert_eq!(past[0].shows[0].episodes[0].episode, 1);

    assert!(db.schedule(root, 30, 3, info.clone()).await?.is_empty());
    assert!(db.schedule(root, 0, 0, info).await?.is_empty());

    Ok(())
}

/// A remote is only changed through the show that owns it.
#[tokio::test]
async fn show_remote_changes_require_the_owning_show() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Database::open(dir.path().join("test.db"), OpenMode::Bulk, 1)?;

    let a = api::ShowId::new(1);
    let b = api::ShowId::new(2);
    db.create_show(a, "A", None, "").await?;
    db.create_show(b, "B", None, "").await?;
    db.add_remote(a, None, &Remote::tmdb(1)).await?;
    db.add_remote(b, None, &Remote::tmdb(2)).await?;

    let remotes = |id| {
        let db = &db;
        async move { Ok::<_, anyhow::Error>(db.show_by_id(None, id).await?.context("show")?.remotes) }
    };

    let before = remotes(b).await?;
    let foreign = before[0].id;

    db.set_remote_enabled(a, foreign, false).await?;
    db.set_remote_sync_kinds(a, foreign, Some(api::SyncKindSet::empty()))
        .await?;
    db.set_remote_cache(a, foreign, None).await?;
    db.reorder_remotes(a, vec![RemoteId::random(), foreign])
        .await?;
    db.update_remote(a, foreign, None, &Remote::tmdb(3)).await?;
    db.remove_remote(a, foreign).await?;

    assert_eq!(remotes(b).await?, before);

    db.remove_remote(b, foreign).await?;
    assert!(remotes(b).await?.is_empty());
    assert_eq!(remotes(a).await?.len(), 1);
    Ok(())
}

/// XEM, AniDB and scene remotes keep their values and a show can hold several
/// AniDB remotes (one per cour).
#[tokio::test]
async fn xem_anidb_scene_remotes_round_trip() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Database::open(dir.path().join("test.db"), OpenMode::Bulk, 1)?;

    let show = api::ShowId::new(1);
    db.create_show(show, "Frieren", None, "").await?;

    let added = [
        Remote::new(RemoteSource::Anidb, api::RemoteValue::Int(17617)),
        Remote::new(RemoteSource::Anidb, api::RemoteValue::Int(18603)),
        Remote::new(
            RemoteSource::Xem,
            api::RemoteValue::Str("tvdb/424536".into()),
        ),
        Remote::new(
            RemoteSource::Scene,
            api::RemoteValue::Str("Sousou no Frieren".into()),
        ),
        Remote::new(RemoteSource::Scene, api::RemoteValue::Str("24".into())),
    ];

    for remote in &added {
        db.add_remote(show, None, remote).await?;
    }

    let remotes = db.show_by_id(None, show).await?.context("show")?.remotes;
    let mut stored = remotes.iter().map(|r| r.remote.clone()).collect::<Vec<_>>();
    stored.sort_by_key(|r| r.to_string());
    let mut expected = added.to_vec();
    expected.sort_by_key(|r| r.to_string());
    assert_eq!(stored, expected);
    Ok(())
}

/// A show's numbering survives a round trip, and XEM's codes come back by
/// system in episode order without double episodes' second parts.
#[tokio::test]
async fn show_numbering_round_trip() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Database::open(dir.path().join("test.db"), OpenMode::Bulk, 1)?;

    let show = api::ShowId::new(1);
    db.create_show(show, "Frieren", None, "").await?;
    assert_eq!(
        db.show_by_id(None, show).await?.context("show")?.numbering,
        None
    );

    let range = |season, first, last, target_season| api::NumberingRange {
        season,
        first,
        last,
        system: "tvdb".to_owned(),
        target_season,
        target_first: 1,
    };

    let numbering = api::Numbering {
        ranges: vec![range(1, 29, Some(38), 2), range(2, 1, None, 3)],
    };

    db.set_show_numbering(show, Some(numbering.clone())).await?;
    let stored = db.show_by_id(None, show).await?.context("show")?.numbering;
    assert_eq!(stored, Some(numbering));

    db.set_show_numbering(show, None).await?;
    assert_eq!(
        db.show_by_id(None, show).await?.context("show")?.numbering,
        None
    );

    let n = |system: &str, part, season, episode| crate::xem::Numbering {
        system: system.to_owned(),
        part,
        season,
        episode,
        absolute: None,
    };

    let entries = vec![
        vec![n("tvdb", 0, 2, 1), n("anidb", 0, 1, 29)],
        vec![n("tvdb", 0, 1, 2), n("tvdb", 1, 1, 3), n("anidb", 0, 1, 2)],
        vec![n("tvdb", 0, 0, 1)],
    ];

    db.transaction(move |s| s.replace_xem_episodes(show, &entries))
        .await?;

    let (episodes, systems) = db.numbering_codes(show).await?;
    assert!(episodes.is_empty());

    let systems = systems
        .into_iter()
        .map(|s| (s.system, s.episodes))
        .collect::<Vec<_>>();

    assert_eq!(
        systems,
        [
            ("anidb".to_owned(), vec![(1, 2), (1, 29)]),
            ("tvdb".to_owned(), vec![(0, 1), (1, 2), (2, 1)]),
        ]
    );
    Ok(())
}

/// An episode's XEM entry is found through any system's address, the show's
/// alternative names leave out its own title, and a season of another
/// system finds its names through the origin's seasons.
#[tokio::test]
async fn xem_entries_and_names() -> Result<()> {
    use crate::xem::{Name, Numbering};

    let dir = tempfile::tempdir()?;
    let db = Database::open(dir.path().join("test.db"), OpenMode::Bulk, 1)?;

    let show = api::ShowId::new(1);
    db.create_show(show, "Frieren", None, "").await?;

    let n = |system: &str, part, season, episode| Numbering {
        system: system.to_owned(),
        part,
        season,
        episode,
        absolute: None,
    };

    let entries = vec![
        vec![n("anidb", 0, 1, 28), n("tvdb", 0, 1, 28)],
        vec![n("anidb", 0, 3, 1), n("tvdb", 0, 2, 1), n("tvdb", 1, 2, 2)],
    ];

    let name = |season, language: &str, name: &str| Name {
        season,
        language: Some(language.to_owned()),
        name: name.to_owned(),
    };

    let names = vec![
        name(None, "us", "frieren"),
        name(None, "jp", "Sousou no Frieren"),
        name(Some(1), "jp", "Sousou no Frieren"),
        name(Some(2), "jp", "Sousou no Frieren 2nd Season"),
    ];

    db.transaction(move |s| {
        s.replace_xem_episodes(show, &entries)?;
        s.replace_xem_names(show, &names)
    })
    .await?;

    let target = |system: &str, season, episode| {
        Some(api::NumberingTarget {
            system: system.to_owned(),
            season,
            episode,
        })
    };

    let found = db
        .xem_entries(
            show,
            vec![
                target("tvdb", 2, 1),
                target("anidb", 3, 1),
                target("tvdb", 9, 9),
                None,
            ],
        )
        .await?;

    assert_eq!(found[0], found[1]);
    assert_eq!(found[0].len(), 3);
    assert!(found[2].is_empty() && found[3].is_empty());

    let alt = |name: &str| api::AltName {
        name: name.to_owned(),
        origin: api::AltNameOrigin::Xem,
        code: Some("jp".to_owned()),
        language: api::Language::from_iso("ja"),
    };

    let show_names = db.show_by_id(None, show).await?.context("show")?.alt_names;
    assert_eq!(show_names, [alt("Sousou no Frieren")]);

    let linked = |system: &str, season| api::LinkedSeason {
        system: system.to_owned(),
        season,
    };

    let seasons = db
        .xem_season_names(
            show,
            "tvdb".to_owned(),
            vec![
                vec![linked("tvdb", 1), linked("tvdb", 2)],
                vec![linked("anidb", 3)],
                vec![linked("tvdb", 5)],
            ],
        )
        .await?;

    let season = |target, name: &str| api::SeasonAltNames {
        target,
        names: vec![alt(name)],
    };

    assert_eq!(
        seasons,
        [
            vec![
                season(linked("tvdb", 1), "Sousou no Frieren"),
                season(linked("tvdb", 2), "Sousou no Frieren 2nd Season"),
            ],
            vec![season(linked("anidb", 3), "Sousou no Frieren 2nd Season")],
            vec![],
        ]
    );
    Ok(())
}

/// A database created before 2026-10-15-yew-auth.sql, with every migration
/// up to then recorded as applied, root (from its base schema), and alice,
/// who has no password, an unused login link, a used one, tracking and watch
/// history.
fn before_yew_auth_db(path: &Path) -> Result<sqll::Connection> {
    let c = OpenOptions::new().read_write().create().open(path)?;

    c.execute(BEFORE_YEW_AUTH_SCHEMA)?;
    c.execute(MIGRATIONS_INIT)?;
    c.execute(
        "INSERT INTO migrations (id, applied_at) VALUES
            ('2026-06-05.sql', '2026-06-05T00:00:00Z'),
            ('2026-10-01-users.sql', '2026-10-01T00:00:00Z'),
            ('2026-10-01-watch-history-per-user.sql', '2026-10-01T00:00:00Z'),
            ('2026-10-02-user-preferences.sql', '2026-10-02T00:00:00Z'),
            ('2026-10-08-xem-numbering.sql', '2026-10-08T00:00:00Z'),
            ('2026-10-08-xem.sql', '2026-10-08T00:00:00Z'),
            ('2026-10-15-unknown-language-strings.sql', '2026-10-15T00:00:00Z');
        INSERT INTO users (id, login, email, role, created_at)
            VALUES (2, 'alice', 'alice@example.com', 'regular', 1000);
        INSERT INTO shows (id) VALUES (1);
        INSERT INTO user_tracked_shows (user_id, show_id) VALUES (2, 1);
        INSERT INTO watched_episodes (id, user_id, timestamp, show_id, season, episode)
            VALUES (10, 2, 5, 1, 1, 1);
        INSERT INTO user_config (user_id, key, value) VALUES (2, 'theme', '\"light\"');
        INSERT INTO sessions (id, user_id, created_at, expires_at)
            VALUES ('root-session', 1, 0, 32503680000000);
        INSERT INTO login_tokens (id, user_id, expires_at, used_at) VALUES
            ('alice-link', 2, 32503680000000, NULL),
            ('used-link', 2, 32503680000000, 2000);",
    )?;
    Ok(c)
}

/// A database from before 2026-10-15-yew-auth.sql migrates to exactly the
/// schema a fresh one gets, keeping its users, now active, with their passwords, sessions and
/// per-user rows; login links become reset links. A fresh database has no
/// users until the server creates the first administrator.
#[tokio::test]
async fn migrations_move_users_onto_watchword() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let old = dir.path().join("old.db");
    let fresh = dir.path().join("fresh.db");

    drop(before_yew_auth_db(&old)?);
    drop(Database::open(&fresh, OpenMode::Bulk, 1)?);
    let db = Database::open(&old, OpenMode::Normal, 1)?;

    {
        let old = OpenOptions::new().read_write().open(&old)?;
        let fresh = OpenOptions::new().read_write().open(&fresh)?;

        assert_eq!(schema(&old)?, schema(&fresh)?);
        assert_eq!(
            texts(&old, "SELECT id FROM migrations ORDER BY id")?,
            texts(&fresh, "SELECT id FROM migrations ORDER BY id")?
        );
        assert_eq!(
            texts(&fresh, "SELECT login FROM users")?,
            Vec::<String>::new()
        );

        assert_eq!(
            texts(
                &old,
                "SELECT id || ' ' || login || ' ' || coalesce(email, '-') || ' ' || role || ' ' || access || ' ' || method || ' ' || (password_hash IS NOT NULL) FROM users ORDER BY id"
            )?,
            [
                "1 root - admin active password 1",
                "2 alice alice@example.com regular active password 0"
            ]
        );

        // The rebuild of users cascaded into none of the tables referencing it.
        for (table, count) in [
            ("user_tracked_shows", 1),
            ("watched_episodes", 1),
            ("user_config", 1),
            ("sessions", 1),
            ("auth_tokens", 2),
        ] {
            assert_eq!(
                texts(&old, &format!("SELECT CAST(COUNT(*) AS TEXT) FROM {table}"))?,
                [count.to_string()],
                "{table}"
            );
        }

        assert_eq!(
            texts(
                &old,
                "SELECT id || ' ' || kind || ' ' || coalesce(used_at, '-') FROM auth_tokens ORDER BY id"
            )?,
            ["alice-link reset -", "used-link reset 2000"]
        );
    }

    let auth = crate::entry::build_auth(&db, &[]).await?;

    let (root, _) = auth
        .session("root-session")
        .await?
        .context("root's session")?;
    assert_eq!(root.login.as_deref(), Some("root"));
    let request = auth::LoginRequest {
        login: "root".to_owned(),
        password: "root".to_owned(),
    };
    auth.sign_in_password([127, 0, 0, 1].into(), &request)
        .await?;

    let alice = auth.register_info("alice-link").await?;
    assert_eq!(alice.login.as_deref(), Some("alice"));
    assert!(auth.register_info("used-link").await.is_err());
    Ok(())
}

/// The migration refuses to run with foreign keys on, where rebuilding users
/// would cascade into every table referencing it, and changes nothing.
#[test]
fn yew_auth_migration_needs_foreign_keys_off() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("old.db");

    let c = before_yew_auth_db(&path)?;
    c.execute("PRAGMA foreign_keys = ON")?;
    assert!(do_migrations(&c).is_err());

    assert_eq!(
        texts(&c, "SELECT CAST(COUNT(*) AS TEXT) FROM user_tracked_shows")?,
        ["1"]
    );
    assert_eq!(
        texts(
            &c,
            "SELECT name FROM sqlite_master WHERE name = 'login_tokens'"
        )?,
        ["login_tokens"]
    );
    assert_eq!(
        texts(
            &c,
            "SELECT id FROM migrations WHERE id = '2026-10-15-yew-auth.sql'"
        )?,
        Vec::<String>::new()
    );
    Ok(())
}

/// 2026-10-21-watchword-cloudflare.sql moves track's five cloudflare_* keys
/// onto watchword's stored settings, which the auth service then runs with,
/// and leaves settings watchword already stored as they are.
#[tokio::test]
async fn migrations_move_cloudflare_settings_onto_watchword() -> Result<()> {
    const ID: &str = "2026-10-21-watchword-cloudflare.sql";

    let dir = tempfile::tempdir()?;

    let before = |path: &Path, sql: &str| -> Result<()> {
        drop(Database::open(path, OpenMode::Bulk, 1)?);
        let c = OpenOptions::new().read_write().open(path)?;
        c.execute(format!("DELETE FROM migrations WHERE id = '{ID}'; {sql}"))?;
        Ok(())
    };

    let keys = dir.path().join("keys.db");
    before(
        &keys,
        "INSERT INTO config (key, value) VALUES
            ('page_title', 'track'),
            ('cloudflare_access_enabled', 'true'),
            ('cloudflare_team_domain', 'team.cloudflareaccess.com'),
            ('cloudflare_audience', 'aud'),
            ('cloudflare_trust_email_header', 'true'),
            ('cloudflare_verify_jwt', 'false');",
    )?;

    let db = Database::open(&keys, OpenMode::Bulk, 1)?;
    let auth = crate::entry::build_auth(&db, &[]).await?;

    assert_eq!(
        auth.cloudflare().await?,
        Some(auth::CloudflareConfig {
            enabled: true,
            team_domain: "team.cloudflareaccess.com".to_owned(),
            audience: "aud".to_owned(),
            trust_email_header: true,
            verify_jwt: false,
        })
    );

    let c = OpenOptions::new().read_write().open(&keys)?;
    assert_eq!(
        texts(
            &c,
            "SELECT key FROM config WHERE key != 'session_key' ORDER BY key"
        )?,
        ["cloudflare", "page_title"]
    );

    // Only verify_jwt reads as on when missing.
    let sparse = dir.path().join("sparse.db");
    before(
        &sparse,
        "INSERT INTO config (key, value) VALUES ('cloudflare_team_domain', 'team');",
    )?;
    let db = Database::open(&sparse, OpenMode::Bulk, 1)?;
    let auth = crate::entry::build_auth(&db, &[]).await?;

    assert_eq!(
        auth.cloudflare().await?,
        Some(auth::CloudflareConfig {
            team_domain: "team".to_owned(),
            ..auth::CloudflareConfig::default()
        })
    );

    let stored = dir.path().join("stored.db");
    before(
        &stored,
        "INSERT INTO config (key, value) VALUES
            ('cloudflare', '{\"enabled\":true,\"team_domain\":\"saved\"}'),
            ('cloudflare_access_enabled', 'false'),
            ('cloudflare_team_domain', 'stale');",
    )?;
    let db = Database::open(&stored, OpenMode::Bulk, 1)?;
    let auth = crate::entry::build_auth(&db, &[]).await?;
    let settings = auth.cloudflare().await?.expect("the stored settings");
    assert!(settings.enabled);
    assert_eq!(settings.team_domain, "saved");

    let c = OpenOptions::new().read_write().open(&stored)?;
    assert!(texts(&c, "SELECT key FROM config WHERE key LIKE 'cloudflare_%'")?.is_empty());

    // Without any of the keys, nothing is stored.
    let none = dir.path().join("none.db");
    before(&none, "")?;
    let db = Database::open(&none, OpenMode::Bulk, 1)?;
    let auth = crate::entry::build_auth(&db, &[]).await?;
    assert_eq!(auth.cloudflare().await?, None);
    Ok(())
}

/// A show tracked from TMDB whose sync found its TheTVDB id is found again
/// by that TheTVDB id, as a TheTVDB search result carries it.
#[tokio::test]
async fn show_tracked_from_tmdb_is_found_by_its_tvdb_remote() -> Result<()> {
    let db = Database::open_scratch()?;
    let root = db.test_root().await?;
    let show = api::ShowId::new(1);
    db.create_show(show, "Breaking Bad", None, "").await?;
    db.add_remote(show, None, &Remote::tmdb(1396)).await?;
    db.set_show_tracked(root, show, true).await?;
    db.add_remote(show, None, &Remote::tvdb(81189)).await?;

    let remote = Remote::from(String::from("tvdb:81189"));
    assert_eq!(db.show_id_by_remote(&remote).await?, Some(show));
    let found = db.shows_by_remote_id(Some(root), &remote).await?;
    assert_eq!(found.map(|s| (s.id, s.tracked)), Some((show, true)));
    Ok(())
}
