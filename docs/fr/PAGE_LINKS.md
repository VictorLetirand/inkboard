# Liens entre pages

*English version: [../PAGE_LINKS.md](../PAGE_LINKS.md)*

Un objet (forme, note, texte, tableau, image...) peut **pointer vers une autre page** : une petite pastille apparaît dessus, un clic ouvre cette page, et **Retour** revient. Pratique pour une table des matières, ou pour garder le détail d'un bloc sur sa propre page.

## Utiliser les liens

- **Poser un lien :** clic droit sur l'objet, *Lier à une page…*, puis choisir l'une des **autres** pages du tableau (le lien actuel, s'il y en a un, est coché). C'est une étape d'annulation.
- **Le retirer :** clic droit sur l'objet, *Retirer le lien* (annulable aussi).
- **Le suivre :** cliquer sur la petite pastille fléchée au coin supérieur droit de l'objet. La pastille garde la même taille à tous les zooms. Cliquer dessus ne déplace ni ne sélectionne jamais l'objet. Une page jamais affichée est cadrée sur la fenêtre.
- **Revenir :** *Retour*, dans la carte du titre (en haut à gauche), ramène à la page d'origine. Les liens s'enchaînent : *Retour* remonte d'un niveau à la fois, et ignore une page supprimée entre-temps.
- Suivre un lien ne change que la page affichée : rien n'est ajouté à l'annulation, le tableau n'est pas modifié, et cela marche pour un invité en lecture seule. Le texte en cours de saisie est validé d'abord, et le suivi de la vue d'un autre participant s'arrête.

## Règles

- Un lien ne peut pas être posé ni retiré sur un objet **verrouillé**, ni par un invité en lecture seule (un message l'indique).
- **Copier, coller et dupliquer** conservent le lien.
- Si la page liée est **supprimée**, le lien devient *cassé* : la pastille est grise, son info-bulle dit que la page a été supprimée, et un clic ne fait rien. Le lien est conservé : annuler la suppression de la page le répare.
- Les objets d'un calque masqué n'ont pas de pastille.
- Les pastilles sont une aide d'édition : elles ne sont **pas** dessinées dans les exports (PNG, SVG, PDF...), les captures d'écran ni la présentation, et les liens **ne sont pas suivis pendant une présentation**.

## Fichiers et partage

- Un tableau n'est écrit en **version 4** du fichier que si au moins un objet a un lien ; tout autre tableau est écrit exactement comme avant (version 2 ou 3). Un Inkboard plus ancien refuse un fichier version 4 avec un message demandant de mettre à jour, plutôt que de perdre les liens sans le dire.
- Le partage en direct passe au protocole **v8**. Un invité resté en v7 rejoint en lecture seule, comme pour toute version voisine (voir [SHARING.md](SHARING.md)), et mettre Inkboard à jour lui rend l'édition et le suivi des liens.