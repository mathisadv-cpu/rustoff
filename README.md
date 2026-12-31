# Rustoff

Des applications que vous n'utilisez plus gardent de la RAM et de la VRAM. Rustoff les repère, les allège ou les ferme, pour que votre jeu ait la place qu'il lui faut.

**[Télécharger pour Windows](https://github.com/mathisadv-cpu/rustoff/releases/latest)** · [Site](https://mathisadv-cpu.github.io/rustoff/)

![La fenêtre de Rustoff, avec des données d'exemple](docs/avant.png)

## Utilisation

Chaque application a un réglage, que Rustoff retient :

| Réglage | Au nettoyage |
| --- | --- |
| **Garder** | Rustoff n'y touche pas. |
| **Alléger** | Elle reste ouverte et rend la RAM qu'elle n'utilise pas. C'est le réglage de départ. |
| **Fermer** | Elle est fermée. C'est le seul moyen de récupérer sa VRAM. |

En couleur rouille, les débris : sans fenêtre, inactifs depuis au moins une minute, et qui occupent 30 Mo ou plus.

Rustoff peut aussi nettoyer tout seul quand un jeu passe en plein écran, ou quand la RAM dépasse un seuil. Il reste alors près de l'horloge.

## Ce qu'il ne fait jamais

- Fermer une application que vous n'avez pas réglée sur **Fermer**.
- Toucher à l'application au premier plan ou aux composants de Windows.
- Forcer une fenêtre qui demande d'enregistrer : elle reste ouverte et Rustoff vous le dit.
- Envoyer des données sur vous. Il ne contacte que GitHub, pour chercher ses mises à jour.

## Ce qu'il faut savoir

- **Windows ne permet pas de vider la VRAM d'une autre application.** Il faut la fermer.
- **Une application allégée reprend sa RAM quand vous y revenez**, avec parfois un court ralentissement.
- **Le cache de Windows n'est pas de la mémoire perdue.** Rustoff peut le vider, mais l'option est désactivée au départ.
- Une application fermée sans fenêtre visible est arrêtée directement. Ne réglez pas sur **Fermer** un programme qui travaille en arrière-plan.

## Installation

Windows 10 (1809) ou 11, 64 bits. L'installateur n'est pas signé : SmartScreen peut afficher un avertissement. Choisissez alors *Informations complémentaires*, puis *Exécuter quand même*.

## Mises à jour

Chaque jour, Rustoff cherche une nouvelle version sur GitHub. Il vérifie le fichier téléchargé, puis l'installe quand sa fenêtre est fermée et qu'aucun jeu n'est en plein écran. Cela se désactive dans les réglages.

La version 1.0.0 ne sait pas encore le faire : installez la suivante à la main. Une copie installée pour tous les utilisateurs, ou lancée en administrateur, ne se met pas à jour seule.

## Ligne de commande

```
rustoff --status
rustoff --clean --report rapport.json
```

## Compiler

```
cargo test
powershell -ExecutionPolicy Bypass -File installer\build.ps1
```

La seconde commande demande [Inno Setup 6](https://jrsoftware.org/isinfo.php) et crée l'installateur dans `dist`.

| Fichier | Rôle |
| --- | --- |
| `ui/theme.slint` | Couleurs, police et tailles |
| `ui/app.slint` | Écrans |
| `src/plate.rs` | Dessin des tôles |
| `src/engine.rs` | Repérage et nettoyage |
| `src/update.rs` | Mises à jour |
| `src/win.rs` | Appels à Windows |

Pour travailler l'apparence avec des données d'exemple : `$env:RUSTOFF_DEMO="light"; cargo run` (ou `dark`).

## Licence

[MIT](LICENSE). Interface réalisée avec [Slint](https://slint.dev).
