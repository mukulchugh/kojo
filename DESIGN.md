# Kojo design language

![Kojo software factory](assets/kojo-header.svg)

Kojo takes its name from 工場 (kōjō), Japanese for factory. In the illustration, machinery moves a shipment along a rail to a person with a clipboard. In Kojo, independent agents check the same commit and a person decides whether to merge.

## Mark

[![Kojo logo](assets/kojo.svg)](assets/kojo.svg)

Three sawtooth roofs form the top stroke of 工, the first character in 工場. The sun behind them reappears as the dot on the **j** in Kojo.

| Asset | Use | Sizing |
| --- | --- | --- |
| [Square mark](assets/kojo.svg) | Avatar, small icon, document cover | 128 × 128 units. The icon includes its own margin. |
| [Illustrated header](assets/kojo-header.svg) | Repository landing page, wide cover | 1983 × 793. Scale the whole drawing to fit the column. |
| [Social card](assets/kojo-social.svg) | Link preview | 1200 × 630. The caption sits below the illustration. |
| [Portrait poster](assets/kojo-poster.svg) | Social feed | 1080 × 1350. The diagram shows the two standard checks. Flagged changes also require Sentinel. |

The mark carries its own background on both light and dark pages. Keep the roofline, sun and paper background together. For a narrow space where the subtitle gets hard to read, pair the square mark with “Kojo” in live text.

## Color

| Token | Hex | Role |
| --- | --- | --- |
| Ink | `#122B39` | Wordmark, roofs, text on paper and the social card footer |
| Paper | `#FFEBC8` | Icon background and type on ink |
| Vermilion | `#EF3919` | Sun and dot on the j |

The banner, social card and poster embed the same print as a JPEG. The wordmark, emblem and 工場 lettering are vector paths. The 16 px icon keeps the sun and roofline without the lettering.

## Type and layout

- **Wordmark.** The letters in the header are vector paths. Use the artwork for the nameplate and ordinary text for mentions of Kojo.
- **Reading.** Use the host’s sans serif and native headings. On a custom page, start at 16 px with a 24 px line height and keep paragraphs near 65 characters per line.
- **Technical labels.** Use monospace for commands, file paths and commit IDs. Reserve spaced capitals for short drawing labels.
- **Composition.** The open sky on the left holds the wordmark. The rail leads to the operator on the right. Keep both in frame when resizing.
- **Spacing.** On custom surfaces, use 8 px between related items, 16 px inside groups and 32 px between sections. In Markdown, use headings and blank lines.

## Writing a handoff

Start with the observable change. Pair each claim with the action that proves it. Put limits beside the evidence and end with the decision the reader owns.

> **Example**
>
> Going back to a page now shows its saved label immediately. On a first visit, the spinner still appears until the label loads. [See the checks](plugins/kojo-skills/skills/kojo-witness-proof/references/worked-example.md). We haven’t tested sign-out followed by a return visit.

[Back to Kojo](README.md)
