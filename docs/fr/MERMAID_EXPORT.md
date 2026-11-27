# Exporter en Mermaid

*English version: [../MERMAID_EXPORT.md](../MERMAID_EXPORT.md)*

Une page peut s'écrire comme un `flowchart` Mermaid, pour mettre un schéma dans un README, un wiki ou une demande de fusion.

- **Dans l'application :** menu principal, *Exporter…*, *Exporter en Mermaid (.mmd)*. La page courante est exportée.
- **En ligne de commande :** `ink convert tableau.inkboard schema.mmd` (la première page ; `--page N` pour une autre).

## Ce qui est écrit

- Chaque **forme et chaque texte** devient un nœud, son texte en étiquette. Les ellipses sont des cercles, les losanges des décisions, les rectangles arrondis restent arrondis, les autres formes sont des rectangles. Les triangles n'ont pas d'équivalent Mermaid : ils sont écrits en rectangles, et comptés.
- Chaque **flèche liée à une forme aux deux bouts** devient un lien, avec son étiquette, ses pointes (`-->`, `---`, `<-->`) et son trait (pointillé `-.->`, épais `==>`). Une flèche liée à un cadre relie le sous-graphe.
- Un **cadre** (un rectangle vide qui contient d'autres formes) devient un `subgraph` ; le texte en haut du cadre en est le titre ; les cadres dans les cadres s'imbriquent.
- Le sens est de gauche à droite quand le schéma est nettement plus large que haut, de haut en bas sinon.

La sortie ne dépend que de la page : exporter deux fois la même page donne le même texte. Les textes sont échappés avec les codes propres à Mermaid (`#quot;`, `#35;`, `#lt;`…) : guillemets, crochets, `;`, `|`, `<`, retours à la ligne et mots comme `end` ne cassent pas le schéma, et le fichier peut être réimporté (*Importer du Mermaid…*) avec les mêmes nœuds, liens, étiquettes et sous-graphes.

## Ce qui n'est pas écrit

Un flowchart ne peut pas contenir de **traits à main levée, d'images, de tableaux, de flèches non liées à une forme aux deux bouts**, ni d'objets sur des **calques masqués**. Rien n'est perdu en silence : l'application indique combien ont été laissés de côté, et `ink` affiche une note.

La mise en page n'est pas exportée : Mermaid dispose le schéma lui-même, donc positions, tailles et couleurs du tableau ne sont pas conservées.