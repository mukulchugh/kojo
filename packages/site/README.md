# Kojo website

The public landing page for Kojo: plain HTML and CSS, no JavaScript, no npm dependencies.

## Deploy on Vercel

1. Create a separate Vercel project for this site.
2. Set **Root Directory** to `packages/site`.
3. Deploy. `vercel.json` sets the build command, the output folder and the security headers.

There are no required environment variables. The owner attaches the domain later. The site is separate from any kojo-edge deployment and shares no settings, variables or secrets with one.

## Repository links

Links point to `https://github.com/your-org/kojo`. To change them, set the optional build-time variable `PUBLIC_REPO_URL`. The value must start with `https://`, be a valid URL, and contain no spaces, quotes, angle brackets or `user:password@` credentials. An invalid value fails the build. Only the built HTML changes, never the source.

## Build and check

Run these from the repository root:

```sh
node packages/site/scripts/build.mjs
node packages/site/scripts/check-site.mjs layout
```

The build empties its output folder first. That is `dist/`, or a folder you pass as an argument. Run `check-site.mjs` with no mode to list every check.

## Artwork

`kojo.svg`, `kojo-header.svg` and `license.txt` are exact copies of `assets/kojo.svg`, `assets/kojo-header.svg` and `LICENSE`. Change the originals first, then copy them here.
