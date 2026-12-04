id: getting-started
title: Getting started

Setting up track takes two steps: creating your administrator password, and
adding API keys so track can look up shows and movies.

When you start a fresh track server for the first time, it creates an
administrator account (`root` by default, unless configured otherwise) and
prints a one-time *registration link* in the server log. Open that link in
your browser to choose a password and sign in.

![The registration page: the login it is for, and the password
fields](images/register.webp)

Each link works once and expires after seven days. If you lose the link or
forget your password later, run `track issue-link <login>` on the server to
print a new one.

## API keys

Track fetches show and movie details from The Movie Database (TMDB) and
TheTVDB. Both offer free API keys in their account settings. Paste your keys
under ![Settings](icon:cog-6-tooth) **Settings > API keys**.

Until a key is set, that source is skipped. TMDB covers both shows and movies,
while TheTVDB adds show metadata. TheTVDB's subscriber PIN is optional.

![The API keys settings, with both keys filled in and
hidden](images/api-keys.webp)

## Next steps

- [Find and track](finding) the shows and movies you watch.
- [Mark them watched](watching) as you go, from the dashboard.
- [Invite the people](users) you share the server with.
- Look through [Settings](settings) for your theme, time zone and language.

Use the ![Help](icon:question-mark-circle) button in the toolbar to open this
guide from any page, or click the ![Help](icon:question-mark-circle) icon
beside a heading to jump straight to that topic.
