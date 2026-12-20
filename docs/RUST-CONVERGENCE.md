# Factory rejoint STH Code

Le 4 novembre 2026, la direction retenue est une application STH Code en Rust
pour Windows, macOS et Linux, qui réunit le travail avec les agents et
l'orchestration des tâches de Factory. Emdash, Orca et T3 Code sont les trois
références produit confirmées.

STH Code apporte les conversations, les comptes fournisseurs, les projets,
les worktrees, l'historique, Git et la revue. Factory apporte les tâches
dépendantes, leur exécution parallèle, la vérification indépendante, les limites
et les résultats à relire. Le produit commun doit permettre de suivre une
demande jusqu'à un changement validé, puis de reprendre le travail existant.

La version 0.8.0 propose un [moteur Rust autonome](../crates/sth-factory) et son [CLI](../crates/sth-factory-cli). STH Code Community embarque les trois mêmes composants, dont l’adaptateur DSH. La copie des sources se vérifie octet par octet. Le plan, le lancement, la vérification des preuves et le rapport fonctionnent sans application graphique.

Les tests couvrent les dépendances, les tentatives, les avis de revue, la reprise après interruption, les budgets, le pont local STH et les copies Git. Les commandes et les harness peuvent aussi utiliser le bac à sable macOS ou Linux et des conteneurs Docker locaux hors ligne. Les CLI des fournisseurs conservent leurs propres autorisations.

La [version Python v2](../README-python.md) reste disponible dans ce dépôt. Son état SQLite, son cockpit et ses commandes GitHub suivent leurs propres contrats. Le CLI Rust ne migre pas ses exécutions. Ne réutilise pas les dossiers de sortie entre les deux moteurs.

Le parcours documenté dans [le guide du harness](HARNESS.md) se termine par un patch ou une branche locale sur demande. Les essais multiplateformes et les limites sont décrits avec chaque livraison.
