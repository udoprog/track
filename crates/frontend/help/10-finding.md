id: finding
title: Finding and adding shows and movies

Your server starts with an empty library. To add a show or movie, open
![Search](icon:magnifying-glass) **Search** in the toolbar, type a title and
press Enter.

Shows are searched on TMDB and TheTVDB; movies are searched on TMDB. A source
is only searched once its API key is set under **Settings > API keys** (see
[Getting started](getting-started)). Each result shows whether it is a
![Show](icon:tv) show or a ![Movie](icon:film) movie and which sources know
it. Narrow the results with the **Shows** and **Movies** filters:

```track
media-kind
```

![Search results for Breaking Bad: the show and the movie from TMDB, and the
show from TheTVDB, each with a Track button](images/search.webp)

Press ![Track](button:plus) on a result to add it. Track fetches its details
from its sources and opens its page, already tracked for you. Results you
already follow show ![Tracked](icon:check) **Tracked** instead and open the
existing page.

![A freshly added show: its backdrop, title and year, the sources it was
synced from, and its actions](images/show-tracked.webp)

On a phone the results stack, with the button under each one:

![Search results on a phone, the first one already
tracked](images/search-phone.webp)

## Tracking

Adding a title puts it in the server's shared library and marks it as tracked
for you. Only items you are tracking appear in **What's Next**, **Upcoming**
and **Schedule** on your dashboard.

Tracking is personal to each user: clicking the tracking button on a show or
movie page removes it from your dashboard without affecting anyone else on
the server.

```track
tracked
```

## The media list

![Media](icon:film) **Media** shows everything in the library as a poster
grid. Type in **Filter** to search by title in any synced language. **Sort
by** orders the grid by title, release date or when you last watched a title,
and the direction button beside it reverses the order.

The ![Tracked](icon:eye) tracked filter switches between all titles, only
what you track, and only what you do not. The **Next** filter switches
between all titles (**any**), shows with a regular next episode (**regular**),
and shows with a special next episode (**specials**).

Check the boxes on multiple cards to act on several titles at once: track or
untrack them, mark the next episode watched on each show, or mark movies
watched. See [Marking things watched](watching).
