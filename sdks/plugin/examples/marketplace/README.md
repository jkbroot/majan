# Sample marketplace index

A small signed index with one plugin, built from [`../panel-demo`](../panel-demo).

| File | What |
|---|---|
| `panel_demo-1.0.0.json` | The artifact: the exact `plugin.json` bytes the index pins by size and sha256 |
| `meta.json` | Plugin fields the manifest does not carry (author, homepage, license, tags) |
| `index.json` | The index (2-space JSON, trailing newline) |
| `index.json.sig` | base64 of the raw 64-byte Ed25519 signature over the exact bytes of `index.json` |
| `marketplace.pub` | The public key, base64 of the raw 32 bytes (the value of `MAJAN_MARKETPLACE_KEY`) |

**The private key that signed this sample was thrown away right after signing.** Nobody can sign a new version of
this index with it, so never trust `marketplace.pub` on a real server: make your own key.

## How it was made

Run from this folder (the private key lived outside the repository the whole time):

```bash
npx majan-plugin keygen --out /somewhere/private      # prints the public key
(cd ../panel-demo && npx majan-plugin build --out ../marketplace/panel_demo-1.0.0.json)
npx majan-plugin index add panel_demo-1.0.0.json \
  --url https://raw.githubusercontent.com/jkbroot/majan/main/sdks/plugin/examples/marketplace/panel_demo-1.0.0.json \
  --meta meta.json
npx majan-plugin index sign --key /somewhere/private/marketplace.key   # also moves updated_at forward
```

## Check it

```bash
npx majan-plugin index verify --pub "$(cat marketplace.pub)"
```

Change one byte of `index.json` (even a space) and the check fails.

## Publish your own

Upload `index.json`, `index.json.sig` and every artifact as they are, byte for byte, to an https host, with the
signature at the index URL plus `.sig`. Then point a server at it:

```bash
MAJAN_MARKETPLACE_INDEX=https://plugins.example.com/index.json
MAJAN_MARKETPLACE_KEY=<the public key keygen printed>
```

The sample's artifact URL points at this folder on GitHub, so a test server can install from it end to end:

```bash
MAJAN_MARKETPLACE_INDEX=https://raw.githubusercontent.com/jkbroot/majan/main/sdks/plugin/examples/marketplace/index.json
MAJAN_MARKETPLACE_KEY=$(cat marketplace.pub)
```

Use it only to try the marketplace: its key cannot sign anything new.
The full guide is in Arabic in [`docs/marketplace.ar.md`](../../../../docs/marketplace.ar.md).
