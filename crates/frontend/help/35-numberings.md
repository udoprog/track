id: numberings
title: Other numberings and names

Track uses the episode numbering from a show's main source, usually TMDB.
Other sites and release groups sometimes split or number the same show
differently: TheTVDB may split one long TMDB season into two, AniDB often
gives each broadcast part (cour) its own entry, and release groups may follow
their own *scene* numbering.

When a show is linked to [XEM](remotes) (a cross-reference service for
episode numberings), track shows those alternate numbers right underneath
each episode where they differ.

## On an episode

When an episode has a different number elsewhere, track displays a small
label for each differing numbering, such as **TheTVDB S02E01**. Hover over a
label to see the absolute episode number (counting from episode 1 across the
whole show). A combined double episode appears as **S01E03+04**. Episodes
whose numbers match across sources show nothing extra.

When a single season spans multiple seasons in another numbering, a divider
above the first episode of each part labels the season it belongs to.

## Linking a show to XEM

XEM indexes episodes using TheTVDB's numbering. If a show's episodes already
come from TheTVDB, track matches XEM automatically and hides this setting.
Otherwise, open the show's ![Settings](button:cog-6-tooth) settings and
choose an **Episode numbering** mode:

- **Automatic: same as TheTVDB** assumes the show's seasons and episodes line
  up one-for-one with TheTVDB. If a season's episode count disagrees, a
  warning appears with a **Compare** link to open the range editor.
- **Manual ranges** maps runs of the show's episodes onto the start of a
  season in TheTVDB, AniDB, scene or another numbering. Press
  ![Edit ranges](button:adjustments-horizontal) **Edit ranges** to adjust
  them. Episodes outside any range show no alternate numbers.

The range editor places the show's TMDB episodes in one column beside a
column for each numbering XEM has for the show. Coloured bands connect each
range across all columns: you only need to map a range onto one numbering,
and XEM translates it to the rest.

- Hatched episodes are not covered by any range.
- Amber dashed episodes are not known to XEM.
- Red bands indicate overlapping ranges, which must be fixed before saving.

In automatic mode, the editor previews how automatic matching lines up. Click
**Suggest from episode order** to pair episodes one-to-one and review the
proposed ranges before saving. If the sources put episodes in different
orders, track asks which order to follow first.

To edit ranges manually, click an unmapped episode in any column to start a
new range, or click a mapped episode to select its range. With a range
selected, click two TMDB episodes to set its start and end, or click two
episodes in another numbering column to map it onto them (a single click moves
where it starts). You can also type the episode numbers directly.

## Alternative names

XEM also collects alternate titles for a show and its seasons. View them from
the show's ![Names](button:tag) **Names** button; see [Other names](names).

## Settings

Administrators configure defaults in **Settings > Sources & dates**:

- **Find XEM through**: sets which of a show's remotes track tries (top to
  bottom) when looking it up on XEM. The first match becomes the show's XEM
  remote.
- **Other numberings**: chooses which alternate numberings appear on episodes
  and in what order. By default, TheTVDB, scene and AniDB are shown while
  Trakt and TVRage are hidden.
