# `ink check` et `ink diff`

*English version: [../CLI_CHECK_DIFF.md](../CLI_CHECK_DIFF.md)*

Deux commandes en lecture seule, pour les scripts et les relectures. Aucune n'écrit de fichier.

## `ink check tableau.inkboard [--json]`

Lance la vérification de mise en page (chevauchements, texte qui déborde, flèches à travers des formes, page déséquilibrée…) sur **chaque page**.

- Code de sortie **0** : aucun problème. **1** : au moins un problème. **2** : fichier illisible (absent, abîmé, trop récent, pas un tableau), avec un message `error:` d'une ligne.
- Sortie texte : un bloc par page ayant des problèmes ; `--json` : `{ "ok", "pages": [{ "id", "name", "ok", "issues": [{ "kind", "severity", "message", "ids", "details" }] }] }`.

## `ink diff avant.inkboard apres.inkboard [--json]`

Compare deux tableaux par identifiant de page et d'objet : pages et objets ajoutés, supprimés, modifiés (texte, position, style, liaisons, groupe, verrou, calque, lien, page). La vue d'une page (zoom, défilement) et l'ordre des pages ne sont pas comparés.

- Code de sortie **0** : identiques. **1** : différents. **2** : fichier illisible.
- Sortie texte : une ligne de résumé (`pages: +1 -0 ~0; objects: +2 -1 ~3`) puis une ligne par différence ; les textes tiennent sur une ligne, raccourcis. `--json` donne les mêmes informations avec les textes exacts avant/après.