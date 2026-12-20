# STH Factory

[English](README.md) · [Guide technique](docs/HARNESS.md) · [Atelier modèle local](examples/local-model/README.md) · [Contribuer](CONTRIBUTING.md)

Confie un changement à plusieurs tâches, fais contrôler le résultat et choisis le patch à conserver. Factory travaille sur le dernier commit Git. Tu peux continuer à modifier tes fichiers pendant la revue.

**Version 0.8.0 · Rust · MIT**

Le terminal et STH Code Community utilisent le même moteur. La démo fonctionne hors ligne avec Git, sans compte ni modèle.

## Essayer en une commande

Depuis le dossier des sources, avec Git et rustup installés, lance la démo.

```sh
cargo run --locked --bin sth-factory -- demo --output ../visite-factory
```

Ouvre `../visite-factory/review.html`. Avec le binaire précompilé, exécute `./sth-factory demo` ou `.\sth-factory.exe demo` puis ouvre le chemin indiqué.

![Revue des cinq tâches de la démonstration](docs/images/factory.png)

Les deux travailleurs de la démo sont des scripts. L’un modifie la règle de livraison gratuite, l’autre son guide. Les commandes de test et les opérations Git s’exécutent réellement.

1. Dans **boundaries**, ouvre la première tentative. Une commande de 50 € paie encore la livraison.
2. Dans **shipping**, compare les deux essais. Le diagnostic a été renvoyé au travailleur qui a corrigé le seuil dans une copie neuve.
3. Dans **acceptance**, vérifie le patch cumulé. La revue demande un avis humain sur le tarif, même après la réussite des tests.
4. Retrouve la note non commitée dans `source/README.md` et le fichier non suivi `source/notes.txt`.

Le rapport tient dans un fichier HTML autonome. Il permet de lire les écarts et d’enregistrer le patch. Pour partager un résumé sans code, sans commentaires et sans journaux, génère un rapport avec `--metadata-only`.

## Tester ton projet

Installe la commande depuis ces sources ou place le binaire sur le PATH.

```sh
cargo install --locked --path crates/sth-factory-cli
cd /chemin/vers/ton-projet
sth-factory doctor
sth-factory init --destination ../regles
sth-factory plan --config ../regles
```

Lis `plan.json` et `policy.json`. Le plan proposé lance les tests détectés. Les copies Git partent du dernier commit. Par défaut, les commandes ont les droits de ton utilisateur. Travaille sur un projet de confiance. Sur Mac ou Linux, ajoute `--sandbox` à `init` pour exiger le bac à sable système. Tu peux aussi [exécuter les tests dans Docker](docs/HARNESS.md#offline-containers).

```sh
sth-factory run --config ../regles --output ../essai
sth-factory verify --run-dir ../essai
sth-factory report --run-dir ../essai --output ../revue.html
```

Choisis un nouveau chemin pour chaque sortie. Si aucun test n’est détecté, le [guide du harness](docs/HARNESS.md#write-a-plan) montre comment enregistrer une commande. Les journaux, prompts, fichiers et patchs peuvent être privés. Vérifie le rapport avant tout partage.

## Aller plus loin

- [Essayer un modèle local](examples/local-model/README.md) sur un calcul erroné et trois tests.
- [Joindre une fiche locale STH](docs/HARNESS.md#sth-library) à l’éditeur avec son empreinte et garder la bibliothèque hors de Git.
- [Brancher un agent ou une équipe](docs/HARNESS.md#provider-clis) avec les droits de son compte.
- [Écrire ton propre harness](docs/HARNESS.md#worker-protocol) en lisant une demande JSON sur l’entrée standard.
- [Suivre, suspendre ou reprendre](docs/HARNESS.md#supervision-and-recovery) une exécution interrompue.
- [Exporter le patch ou créer une branche locale](docs/HARNESS.md#human-handoff) après vérification de son empreinte.

La version Python v2 reste dans le [dépôt complet](https://github.com/Skills-transfer-hub/sth-factory), avec son guide `README-python.md`. Son cockpit, sa base SQLite et ses anciens visuels restent séparés de l’archive Rust autonome.

Sources du projet sous [MIT](LICENSE). Conserve aussi la [notice Rust](crates/sth-factory/LICENSE). Les licences des dépendances sont jointes aux distributions binaires.
