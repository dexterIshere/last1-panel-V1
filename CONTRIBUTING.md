# Contributing

## Before pushing to main

```bash
cargo fmt --all --check
cargo +stable clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
bun run check
```

Every push to `main` publishes a release on last1.fun through CI, so keep it green.

## Release notes

If a commit changes something players see or feel, add a short line for them in
the commit trailers, French and English:

```
Joueurs: La carte graphique se libère d'un clic dans Performances.
Players: The graphics card unlocks in one click in Performance.
```

One simple sentence, no file names, no tech words. Several changes, several
pairs. Nothing players would notice (tools, CI, tests, refactors): no line.
Keys stay without accents, git doesn't pick up `Nouveauté:` as a trailer.

CI collects them (`tools/release-notes.sh` → `release-notes.tsv`, embedded by
`core/build.rs`) and the app shows them after an update
(`core/src/release_notes.rs`). Same format as go-to-linux.

## Critical fixes

A fix players need right away (broken desktop, game won't launch...) also gets
`Critique: oui`. That release then installs without a click, never mid-game.
Everything else is just offered ("Update").

## French UI text

French puts a narrow no-break space (U+202F) before `;` `:` `?` `!`. A test
checks it, so don't type a regular space there.
