# Can a local model fix a failing program?

## Atelier en français

Le petit projet contient volontairement un calcul faux. Trois tests vérifient le montant, le rejet des valeurs négatives et le calcul exact sur de grands entiers. Le modèle reçoit seulement `prices.py`. Il peut apprendre ce qui manque grâce aux résultats du contrôle indépendant.

Prépare un serveur local de confiance, compatible avec `POST /v1/chat/completions`. Le client contacte uniquement `127.0.0.1`. Choisis l’identifiant du modèle chargé et le port du serveur. Aucun modèle n’est fourni. Depuis la racine des sources, suis les commandes ci-dessous. Le premier lancement des tests doit échouer.

La commande facultative `sth-factory models --port 1234` liste les identifiants annoncés par le serveur. Elle n’envoie aucun fichier. Si le serveur ne propose pas cette liste, indique directement son identifiant à `init`.

Le plan demande une seconde lecture au même modèle. La commande Python exécute les tests séparément. Si les trois tentatives échouent, la revue du dernier diagnostic reste disponible. La qualité et la durée dépendent du modèle.

## English lab

Use a trusted local server supporting Chat Completions, a Python 3 interpreter and Git. The model sees only the editable source. The tests also require rejecting negative inputs, deliberately left out of the initial goal. Diagnostics from the independent check can reveal that requirement. A second model request performs the read-only review.

Run from the root of the source tree. Install `sth-factory` first or replace it with its full path. Choose a new directory for the lab. If your server implements `GET /v1/models`, use `sth-factory models --port 1234` to list its IDs without sending any code.

```sh
python3 examples/local-model/prepare.py ../factory-prices
cd ../factory-prices
python3 -B -m unittest -v
```

Expect three failures. Substitute your server's actual model ID and port. The policy below requires an OS sandbox for the checks and the harness. Use macOS with `sandbox-exec` or Linux with working bubblewrap. If you choose local execution without `--sandbox`, review the project and model first. Their commands can access your user account.

```sh
sth-factory init --destination ../prices-rules \
  --model default_model --port 1234 --edit prices.py --review --sandbox \
  --goal "Fix total in prices.py so the result includes net_cents plus a 20 percent tax rounded down to integer cents. Use integer arithmetic only. Keep the tests unchanged."
sth-factory plan --config ../prices-rules
sth-factory run --config ../prices-rules --output ../prices-run
```

Inspect the result, including failed attempts. A failed run exits with status 1. Its receipt can still be valid.

```sh
sth-factory verify --run-dir ../prices-run
sth-factory report --run-dir ../prices-run --include-logs --output ../prices.html
sth-factory review --run-dir ../prices-run --task change --attempt 1
git status --porcelain
```

Open `../prices.html`. The original source should still contain the initial bug and `note.txt` should remain untracked. On success, compare the exact calculation and the exception against the tests. The **money** flag is independent of the model's verdict.

Try a second configuration with `--context test_prices.py`. Compare the number of attempts. Use fresh paths and the same model for a fair comparison. This exercise measures one small example. It cannot predict general model quality.
