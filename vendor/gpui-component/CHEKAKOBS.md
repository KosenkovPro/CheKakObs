# gpui-component 1.0.0

Library source and locales from crates.io, gpui-kit commit 9c586e3a6ee147841a75aed97a33dcc8f47a870f, crates/component. Apache-2.0, see LICENSE-APACHE. Upstream package checksum 9f7120d6584a1008974c4cd47085dc7e3a418db22dc499fa2fac062961300339. Separate test and benchmark targets omitted.

CheKakObs exposes the current editor search fields through the existing overlay registry. No extra panel or application-global replacement text is created. An explicitly empty editor query clears the displayed query on activation.

После alpha.8 · The editor search panel wraps controls within its pane. Input placeholders, button tooltips, accessible names and the expired selection warning follow the application locale. The Russian and English strings are in locales/ui.yml.

После alpha.8 · Localized editor search counter with reveal, first/last jump and guarded selection actions tied to the active result set.

После alpha.8 · The search overlay consumes Undo and Redo actions propagated by a field with no local history step, keeping them out of the parent editor.

После alpha.8 · Localized body-only search toggle and scope messages in editors with a registered boundary callback. The panel retains the query and replacement fields while switching scope.

После alpha.8 · Localized notice for a suspended selection search with an exact-text recovery snapshot.

После alpha.8 · Localized on-demand replacement summary in the search panel. Guard both replacement actions during composition and against stale panel results.
