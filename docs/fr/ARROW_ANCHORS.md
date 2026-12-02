# Choisir où une flèche s'accroche

*English version: [../ARROW_ANCHORS.md](../ARROW_ANCHORS.md)*

Quand vous dessinez une flèche, ou déplacez l'une de ses extrémités sur une forme, l'endroit où vous relâchez décide de l'accroche :

- **Près du contour** de la forme (à environ 10 points à l'écran, à l'intérieur ou à l'extérieur) : l'extrémité est **fixée à ce point du contour**. Cela vaut pour le vrai contour d'un rectangle, d'une ellipse, d'un losange ou d'un triangle.
- **Près d'un repère** (à environ 14 points) : l'extrémité est **aimantée au repère**. Les repères sont le milieu des quatre côtés et, pour un rectangle, ses quatre coins ; pour un losange ou un triangle, ses sommets (et le milieu de la base du triangle).
- **Au milieu de la forme** : l'extrémité reste **automatique**, comme avant : la flèche part du côté qui fait face à l'autre extrémité et suit quand vous déplacez les objets.

Les distances se mesurent à l'écran : elles ne dépendent pas du zoom. Sur une petite forme elles se réduisent pour que son milieu reste atteignable.

Pendant que vous faites glisser une extrémité sur une forme, ses repères s'affichent en petits points et le point où l'extrémité serait fixée est entouré d'un anneau. Sur une flèche sélectionnée, une extrémité fixée à un endroit choisi est dessinée **pleine**, une extrémité automatique est **creuse**.

Une extrémité fixée est enregistrée comme une position dans la boîte de la forme : elle **suit la forme** quand vous la déplacez, la redimensionnez ou la tournez. Déplacer une extrémité est une seule étape d'annulation. Maj et l'aimantation à la grille ne changent rien pour une extrémité relâchée sur une forme. Si un agent avait imposé un *côté* à cette extrémité, la fixer retire le côté (sinon il l'emporterait).

Les fichiers conservent les extrémités fixées (le format les connaissait déjà). Les fichiers draw.io les portent en `exitX`/`exitY` et `entryX`/`entryY`, écrits avec deux décimales : un point relu depuis draw.io peut différer d'au plus un demi-centième de la taille de la forme. Copier-coller les conserve.