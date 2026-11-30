# Zoomer dans un lien

*English version: [../ZOOM_INTO_LINK.md](../ZOOM_INTO_LINK.md)*

Une option du menu principal, *Affichage > Zoomer dans les liens*, **désactivée par défaut**. Un objet lié montre à l'intérieur de lui la page vers laquelle il mène, et zoomer dedans entre dans cette page sans saut de l'image.

- **Aperçu :** l'option activée, un objet lié qui couvre au moins 25 % de la fenêtre et mesure au moins 160 points de large montre sa page à l'intérieur : la page est cadrée dans le rectangle de l'objet (jamais étirée), coupée à ce rectangle, et apparaît par un court fondu (150 ms). Elle reste jusqu'à ce que l'objet couvre moins de 18 % (pas de clignotement autour du seuil). Ce que l'objet dessine lui-même reste dessous, atténué. L'aperçu n'est que de la peinture : on ne peut ni le sélectionner ni le modifier, il n'est pas dans les exports (PNG, SVG, PDF), la présentation ni les captures, et le document n'est jamais touché.
- **Profondeur :** deux niveaux. La page montrée, et ce que montrent ses propres objets liés ; au-delà, un objet lié se dessine comme d'habitude, avec son badge. Un lien vers une page en cours de dessin (A vers B vers A, ou un objet lié à sa propre page) se dessine comme un objet ordinaire.
- **Pas d'aperçu** pour un objet verrouillé, sur un calque masqué ou verrouillé, un lien vers une page supprimée ou vers la page de l'objet, ou un objet pivoté (aucune vue ne peut correspondre à une image pivotée : il s'ouvre avec le fondu comme avant).
- **Passage de relais :** zoomer avec le pointeur sur un objet qui couvre au moins 60 % de la fenêtre fait de la page liée la page courante, avec une vue calculée pour que chaque point de l'écran reste à sa place : ni fondu, ni saut. Dézoomer sous 85 % du zoom d'arrivée revient de la même façon. Plusieurs niveaux s'enchaînent (A, puis B, puis C). *Retour* fonctionne toujours.
- **Jamais** quand la vue bouge d'elle-même ou que vous faites autre chose : ajustement automatique, saut de recherche, suivi d'un participant, présentation, geste en cours, texte en cours de saisie ; les aperçus ne sont alors pas dessinés non plus.
- **Pas de va-et-vient :** après un saut, plus rien ne s'ouvre ni ne se ferme avant un nouveau geste de zoom (une pause d'environ un tiers de seconde).
- Le document n'est jamais modifié : pas d'annulation, et cela marche en lecture seule et en session partagée. L'option n'est pas enregistrée avec le tableau.
- Seuls les objets qui ont un cadre (formes, notes, images) montrent une page, pas les flèches ni les traits.
- **Coût :** l'aperçu redessine la page liée ; une grande page montrée dans plusieurs objets coûte à peu près autant que de dessiner ces pages. Avec l'option activée et aucun aperçu affiché, un tableau n'est pas plus lent (mesuré sur 100 000 objets).