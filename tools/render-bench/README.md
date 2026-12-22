# render-bench

Banc de test du rendu d'ArasakaOS. Lance `arasaka-shell --snapshot` sur toute la matrice d'options, chaque run dans son propre bac à sable, vérifie les rendus et écrit une galerie.

## Lancer

```
cargo build --release -p arasaka-shell -p render-bench
target\release\render-bench.exe
```

La galerie : `tools\render-bench\out\index.html`. Matrice complète : 533 runs, environ 10 000 rendus, 6 à 7 minutes sur 6 workers.

Options :

- `--only a,b` : seulement les runs dont le nom contient un des mots, ou dont le groupe est l'un d'eux (`pair`, `palette`, `screens`, `layout`, `glass`, `option`, `reads`, `settings`, `apps`). `out\` est vidé avant : la galerie ne montre alors que ces runs.
- `--jobs N` : runs en parallèle. Par défaut, la moitié des cœurs, de 2 à 8.
- `--shell chemin` : un autre `arasaka-shell.exe` que `target\release`.
- `--out dossier` : les rendus, les écarts et la galerie ailleurs que dans `out\` (aussi pour `approve`), pour relire sans rien écrire dans le dépôt hors de la référence.

Après relecture des rendus, `render-bench approve` les prend comme référence (`baseline\manifest.tsv` et `baseline\blobs\`). `approve --only ...` ne remplace que ces runs. Avec les runs `reads`, `approve` réécrit aussi `common\src\theme\reads.txt`.

## Mémoire

`render-bench soak [--cycles N]` lance un seul shell dans un bac à sable, sans le verrou d'instance unique, ses fenêtres masquées (cloak) et jamais activées, sans barre d'état système, crochets, raccourcis ni zone de travail. Il joue N fois (30 par défaut) un cycle fixe par ses propres appels : nouveau fond d'écran, palette changée à chaud, Start, recherche, menu, Alt+Tab, deux panneaux, défilement du rail, écrans éteints puis rallumés. Il écrit après chaque cycle les octets privés, le working set, la mémoire vidéo dédiée, les threads, handles, objets GDI et USER, et les fenêtres visibles (0 attendu) dans `out\soak.tsv`. Refusé hors `ARASAKA_BENCH` ou si `ProgramData` est le vrai.

## Ce que fait un run

- Bac à sable : `ProgramData`, `LOCALAPPDATA` et `APPDATA` redirigés vers `out\work\<run>`. Applis, groupes, épingles, actions et fonds d'écran sont ceux du banc. Bureau et Téléchargements pointent aussi dans le bac à sable.
- `ARASAKA_BENCH=1` fige les données du shell : pas de fenêtres ouvertes lues, jauges, réseau, appareils, notifications, heure du calendrier et barre d'état fixes. `ARASAKA_SCREENS` donne de faux écrans (`x,y,w,h,échelle;...`, le premier est le principal).
- Aucune capture d'écran, aucune entrée simulée, rien d'écrit hors de `out\`.

## Matrice

| Groupe | Contenu |
|---|---|
| pair | famille x côté de la barre x verre x palette claire ou sombre : 64 runs, chacun avec toutes les surfaces et tous les états |
| palette | les 23 palettes sur l'écran de référence |
| screens | 100, 125 et 150 %, 1, 2 et 3 écrans, barre secondaire compacte ou coupée |
| layout | tous les ordres de coins des widgets x côté de la barre x côté du rail : 192 runs, bureau seul |
| glass | familles x palettes x verre sur fonds noir, blanc et rayures fines ; force du verre 0 à 100 aussi sur bandes larges (96 px), où un givre léger laisse lire les grandes formes ; forces 50 et 100 sur les autres familles |
| option | un run par autre valeur de chaque réglage : widgets, layout, rôles, surcharges par élément, chaque token au min et au max, chaque variante des animations du dock |
| reads | chaque token partagé (hors mouvement) poussé à son extrême, widget par widget, sur bureau, menu du rail, boot et verrouillage : les tokens qui changent un widget forment `reads.txt`, ce que ses réglages fins montrent ; un `reads.txt` différent de la mesure est signalé |
| settings | la fenêtre Paramètres, chaque page (sections avancées ouvertes, plus une recherche), par famille, palette claire, en français et en anglais : `topbar --settings --page <id> --snapshot` sous `ARASAKA_BENCH` |
| apps | les trois applis sur leurs données fixes, par famille, en français et en anglais, sur palette claire et à 150 % : l'explorateur (dossier, fenêtre étroite, dossier vide, corbeille pleine et vide), le gestionnaire des tâches (processus, performances, détails, services, démarrage) et les paramètres Windows (écran, son, réseau, applications, personnalisation, à propos), chacune lancée avec `--snapshot` sous `ARASAKA_BENCH` |

Les familles, palettes, éléments, tokens et variantes viennent du catalogue de `winrust-common` : un nouveau token entre dans la matrice sans toucher au banc. Les réglages `theme.json` et les clés `layout.` sont listés dans `src\matrix.rs`.

Surfaces par run : bureau, dock (repos, survol, appui, glisser, marques), barre d'état, indice de sortie, Start et sa recherche, les six panneaux, menu, aperçu, Alt+Tab, OSD, deux toasts, l'invite de renommage (ouverte et refusée), le menu du rail, les barres des autres écrans. Animations du dock en bandes à 0, 25, 50, 75 et 100 % (`film-dock-*`).

## Contrôles

- Pixels : écart à la référence au-delà de 24 par canal, horloge du bureau masquée (elle lit l'heure de la machine). Image de diff dans `out\diff`.
- Disposition : widgets qui se recouvrent, qui passent sous le dock ou la barre d'état, ou qui sortent de leur écran.
- Verre : T, part du fond qui traverse la plaque, et S, part des rayures de 12 px qui survit au flou.
- Contraste de chaque texte contre son fond mesuré : 4,5:1, 3:1 pour le texte estompé ou grand.
- Texte coupé : boîte qui dépasse l'image, ou encre qui s'arrête bien avant la fin de la boîte.
- Run en échec, surface manquante, clé d'option inconnue.

## Hors banc

Les animations jouées par DirectComposition (ouvertures de panneaux, fondus, glissés, boot, veille, fond d'écran) ne passent pas par le snapshot.
