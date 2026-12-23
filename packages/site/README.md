# Kojo website

The public landing page for Kojo. It is plain HTML and CSS with one small script for the copy buttons, has no npm dependencies, and works with JavaScript turned off.

## Deploy on Vercel

1. Create a separate Vercel project for this site.
2. Set **Root Directory** to `packages/site`.
3. Deploy. `vercel.json` sets the build command (`node scripts/build.mjs`) and the output directory (`dist`).

The build needs no environment variables, and `dist/` is never committed. The owner attaches the domain later.

This site is separate from the edge service. It is deployed on its own and shares no settings, variables or secrets with that service's deployment.

## Repository links

The source links point to `https://github.com/your-org/kojo`. To point them somewhere else, set the optional build-time variable `PUBLIC_REPO_URL`. The value must start with `https://`, be a valid URL, and contain no spaces, quotes, angle brackets or `user:password@` credentials. An invalid value stops the build with a message that names `PUBLIC_REPO_URL`. Only the built HTML changes.

## Build and check

Run these from `packages/site`:

```sh
node scripts/build.mjs
node scripts/check-site.mjs layout
```

`check-site.mjs` takes one mode: `layout`, `build`, `isolation <base-ref>`, `secrets`, `content`, `domain`, `links`, `html`, `palette`, `browser`, `assets`, `no-third-party`, `readme`, `typography`, `layout-rhythm`, `repo-url-set` or `repo-url-invalid`. It prints `PASS <mode>`, or `FAIL` with the file and reason.

The `browser` mode needs Chrome or Chromium (set `CHROME_BIN` if it is not on a usual path). It saves four screenshots under `/tmp`.

## Artwork

`kojo.svg` and `kojo-header.svg` are exact copies of the files in the repository's `assets/` folder, and `license.txt` is an exact copy of `LICENSE`. Change the originals first, then copy them here.
