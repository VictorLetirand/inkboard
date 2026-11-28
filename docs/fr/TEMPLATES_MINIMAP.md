# Modèles et mini-carte

*English version: [../TEMPLATES_MINIMAP.md](../TEMPLATES_MINIMAP.md)*

## Nouveau à partir d'un modèle

Menu principal, *Nouveau à partir d'un modèle* : un tableau vide, un **Kanban**, une **Rétrospective**, une **analyse SWOT**, un **logigramme** et une **architecture à trois niveaux**. L'application les construit elle-même, dans la langue de l'interface, avec des formes, des notes et des flèches ordinaires : aucun fichier, aucune image, aucun réseau, et le résultat est un tableau comme un autre (l'annulation part de lui). La même question que pour *Nouveau tableau* est posée quand le tableau courant a des changements non enregistrés, et rien ne change avant votre réponse. Non proposé à un invité d'une session partagée.

## Mini-carte

*Affichage > Mini-carte*, **désactivée par défaut** (non enregistrée dans le tableau). Une petite carte en bas à droite, au-dessus de la carte *Partager*, montre toute la page avec la partie visible entourée. Un clic ou un glissement dedans déplace la vue et ne fait rien d'autre, quel que soit l'outil. Elle n'est jamais dans une présentation, une capture ou un export, et n'est pas dessinée dans une fenêtre de moins de 640 points ni quand elle recouvrirait une autre carte.

Elle reste peu coûteuse sur un grand tableau : au plus 1 500 rectangles sont dessinés (le tableau est échantillonné), et le tableau n'est mesuré à nouveau que s'il change, au plus quatre fois par seconde. Mesuré en version de débogage, 100 000 objets se mesurent en 5 ms environ.