# ROB RUN Helper

Overlay pour **ROB RUN** : dans les coffres et dans ton sac, il entoure les objets à garder pour
la Collection Table (or = set à 500 000 $, bleu = 150 000 $, vert = 50 000 $). Il suit aussi les
timers des tables de weed et des établis de contrebande, et liste les sets du dernier coffre avec
les pièces manquantes et où les trouver.

![Écran principal](docs/apercu.png)

## Installer

1. Télécharger `RobRunHelper-rs.exe` dans la dernière [release](../../releases/latest). C'est un
   seul fichier, rien d'autre à installer.
2. Le lancer. Windows peut afficher « Windows a protégé votre ordinateur » (l'exe n'est pas
   signé) : « Informations complémentaires » puis « Exécuter quand même ».
3. Mettre le jeu en plein écran fenêtré (borderless).

Quatre façons de marquer les objets (écran Overlay › Options) : cadre, liseré fin, halo intérieur
ou point.

Touches depuis le jeu : **F9** active ou met en pause l'overlay (modifiable), **F8** signale un
objet raté (capture enregistrée dans `captures\`).

Réglages, timers, captures et données du jeu sont dans `%LOCALAPPDATA%\RobRunHelper`. Pour mettre
à jour, remplacer l'exe : les réglages sont gardés.

## Ce que fait l'outil (et ne fait pas)

- Il **lit l'écran**, comme OBS. Il n'ouvre pas le processus du jeu, n'y injecte rien et ne
  touche pas à ses fichiers.
- Les cadres sont **invisibles dans OBS et Discord**. Pour les montrer, ouvrir la fenêtre
  d'aperçu (écran Overlay) et partager cette fenêtre.
- Résolutions prises en charge : 1440x1080 (4:3) et 1920x1080 (16:9).

## Compiler

Tout passe par Docker :

```sh
docker compose run --rm tests        # tests (Linux)
docker compose run --rm build        # exe Windows (cargo-xwin)
docker compose run --rm check-win    # clippy pour Windows
```

L'exe est dans `target/x86_64-pc-windows-msvc/release/RobRunHelper-rs.exe`. Les données du jeu
(`data/`) y sont embarquées à la compilation.

Le code est en Rust : `rr-vision` (détection des grilles et reconnaissance des objets),
`rr-core` (logique, réglages, timers), `rr-win` (capture d'écran et overlay Windows), `rr-app`
(fenêtre et démarrage).

## Données

Catalogue des objets, sets et icônes d'après [metaforge.app](https://metaforge.app). Outil de
fan, sans lien avec les éditeurs du jeu.

## Licence

Code sous licence [MIT](LICENSE). Les données du jeu (`data/`, icônes comprises) restent à leurs
ayants droit.
