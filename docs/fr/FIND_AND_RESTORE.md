# Rechercher dans le tableau et points de restauration

*English version: [../FIND_AND_RESTORE.md](../FIND_AND_RESTORE.md)*

## Rechercher (Ctrl+F)

**Ctrl+F** (ou *Rechercher dans le tableau* dans le menu principal, sous *Tout sélectionner*) ouvre une petite barre de recherche en haut à droite. Saisissez un texte : le tableau saute au premier résultat.

- **Ce qui est cherché :** le texte des formes, des notes, des textes et des blocs de code, les cellules des tableaux, les étiquettes des flèches et la source LaTeX des formules, sur **toutes les pages**. Un objet compte une seule fois, même si le texte y figure plusieurs fois.
- **Comment :** la casse ne compte pas, les accents comptent (`ete` ne trouve pas `été`), un morceau de mot suffit. Les objets des calques masqués sont ignorés ; les objets verrouillés sont trouvés.
- **Passer d'un résultat à l'autre :** **Entrée** va au suivant, **Maj+Entrée** au précédent (en boucle), les boutons fléchés font de même, **Échap** ou la croix ferme la barre. Le compteur affiche `2 / 7` ; « Aucun résultat » s'affiche si rien ne correspond.
- **Un saut** change de page si besoin, sélectionne l'objet (tout le groupe s'il est groupé) et le centre sans zoomer davantage.
- La recherche ne modifie jamais le tableau (rien n'est ajouté à l'annulation). Elle n'est pas disponible pendant une présentation. Si votre fichier de raccourcis donne déjà Ctrl+F à une autre commande, cette attribution est conservée, un message l'indique une fois au démarrage, et la recherche reste sans raccourci tant que vous n'en réglez pas un dans *Raccourcis clavier* (l'entrée de menu fonctionne toujours).

## Points de restauration

Un point de restauration est une **copie complète du tableau** (texte en cours de saisie compris) à laquelle vous pouvez revenir plus tard.

- **En créer un :** menu principal, *Créer un point de restauration*. *Points de restauration…* liste les points du tableau courant avec son nom, l'ancienneté (« il y a 5 min »), manuel ou automatique, et le nombre de pages.
- **Points automatiques :** au plus un toutes les 10 minutes, et seulement si le tableau a changé depuis le dernier point. Un point est aussi fait juste avant l'ouverture d'un point.
- **Combien :** on garde les 20 derniers points manuels et les 20 derniers automatiques de chaque tableau ; les plus anciens sont supprimés. Seuls les fichiers écrits par Inkboard à cet endroit sont supprimés.
- **Ouvrir un point n'écrase jamais un fichier.** Son contenu s'ouvre comme un **nouveau tableau non enregistré** (*Enregistrer* demande où le conserver). Le tableau que vous quittez est d'abord conservé comme point automatique ; si cela échoue, rien n'est ouvert. Un point illisible est signalé comme tel dans la liste ; les autres restent utilisables.
- **Où ils sont rangés :** dans le dossier `restore` du dossier de données d'Inkboard, un sous-dossier par tableau (dont le nom découle du chemin du fichier : un tableau déplacé ou renommé commence un nouvel historique ; les tableaux jamais enregistrés partagent le dossier `untitled`) :

  | Système | Dossier de données |
  |---|---|
  | Windows | `%APPDATA%\Inkboard` |
  | macOS | `~/Library/Application Support/Inkboard` |
  | Linux | `$XDG_DATA_HOME/Inkboard`, ou `~/.local/share/Inkboard` |

  Les images que le tableau n'utilise plus sont laissées de côté dans la copie.
- **Indisponible :** dans la version navigateur, quand vous êtes invité d'une session partagée (le tableau est celui d'un autre, et aucune copie n'en est conservée), et quand vous en hébergez une. Les entrées du menu sont alors grisées.
- Les points de restauration sont un filet de sécurité **sur votre ordinateur** ; ce n'est pas une sauvegarde (ils sont rangés à côté de la copie de secours, dans le même dossier).