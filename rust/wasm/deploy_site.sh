#!/bin/bash
# Builds the demo site (build_site.sh) into rust/wasm/site and deploys it to
# Cloudflare with wrangler (wrangler.jsonc: Worker "olaf", static assets,
# custom domain olaf.cashil.dev). Extra arguments go to `wrangler deploy`,
# e.g. --dry-run. Needs a wrangler login (`npx wrangler login`) and what
# build.sh needs.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
"$here/build_site.sh" "$here/site"
cd "$here"
npx --yes wrangler@4.175.0 deploy "$@"
