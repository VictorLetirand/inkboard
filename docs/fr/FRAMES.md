# Cadres

*English version: [../FRAMES.md](../FRAMES.md)*

Un **cadre** est un rectangle qui emporte ce qu'il contient. N'importe quel rectangle peut en devenir un : clic droit, *Transformer en cadre* (et *Libérer le cadre* pour en refaire un simple rectangle). L'outil MCP `add_frame` pose aussi des cadres. À l'écran, un petit carré en pointillés au-dessus de son coin haut gauche distingue un cadre d'un rectangle ordinaire ; il n'est jamais exporté. Les rectangles existants ne changent pas.

- **Déplacer un cadre** (à la souris ou avec les flèches) emporte tous les objets **entièrement contenus au début du geste**, cadres imbriqués et leur contenu compris, sauf les objets verrouillés (et ceux d'un calque masqué). Les flèches liées à une forme déplacée la suivent ; une flèche dont les deux bouts sont dedans est emportée ; celle qui sort du cadre ne l'est pas et reste liée à ce qu'elle relie.
- **Ctrl maintenu** (Commande sur macOS) au début du geste, ou avec les flèches du clavier : le cadre bouge seul.
- **Redimensionner ou supprimer** un cadre ne touche jamais à son contenu.
- **Une seule annulation** par geste, quel que soit le nombre d'objets déplacés. En session partagée, le déplacement de chaque participant emporte le contenu de la même façon.
- **Dupliquer, copier (Ctrl+C, Ctrl+V) ou glisser avec Alt** un cadre emporte son contenu, verrouillé compris. *Couper* retire du tableau le cadre et son contenu, en une seule annulation ; le contenu verrouillé reste en place et n'est pas mis au presse-papiers.
- La marque est le champ facultatif `is_frame` d'un rectangle, dans la version 4 du fichier et du protocole de partage (refusé sur toute autre forme). Les autres formats (draw.io, Excalidraw, JSON Canvas) dessinent le cadre comme un simple rectangle.