# Majan · مَجان

Two copper sails form a split, angular **M**, recalling Majan’s copper exports and maritime trade. An emerald hull anchors the sails and doubles as a sea horizon. Broad shapes, a four-unit central channel, and a four-unit gap above the hull keep the symbol readable at favicon size. The compact geometry gives the backend platform a precise identity rooted in its Omani story.

## Assets

| File | Usage |
| --- | --- |
| `majan-mark.svg` | Transparent square icon and favicon; 64 × 64 viewBox |
| `majan-mark-mono.svg` | Single-colour `currentColor` mark |
| `majan-logo-light.svg` | Outlined bilingual lockup for light surfaces |
| `majan-logo-dark.svg` | Outlined bilingual lockup for dark surfaces |
| `app-icon-512.svg` | 512 × 512 rounded warm-stone tile |
| `preview/` | Each SVG rendered at 16, 32, 256 and 512 px wide; contact sheet |

## Colours

| Role | Hex |
| --- | --- |
| Copper sail | `#d9955b` |
| Deep copper sail | `#b87333` |
| Emerald hull | `#2f7f6a` |
| Warm stone | `#1c1917` |
| Warm white | `#fafaf9` |

The SVGs use the brief’s approximate emerald hex for portability. The panel may continue to use `oklch(0.5 0.105 168)`.

## Usage and typography

Use the standalone mark from **16 × 16 px**, preferably 32 px or larger. Use the complete bilingual lockup at **240 px wide or larger** to keep the Arabic vowel mark and both names readable. Keep at least 8 units of clear space around the 64-unit mark. Preserve the proportions and open channels; use the app icon when a dark container is needed.

Both names are outlined paths preserved from the supplied assets: Inter 600 and IBM Plex Sans Arabic 600, previously shaped with HarfBuzz according to the original README. No installed fonts or external resources are required. The new symbols use simple hand-authored polygon paths, without filters or raster content.

Set CSS `color` on the inline monochrome SVG, or use it as a CSS mask. An SVG embedded as an `<img>` does not inherit its parent’s colour; the standalone default is black. Both logo SVGs are transparent; dark-logo PNG previews are composited on warm stone for inspection.

## Verification

PNG previews were rasterized directly from each SVG with macOS AppKit at all four widths. The 16, 32 and 256 px versions were visually inspected in `preview/contact-sheet.png`, including 8× nearest-neighbour enlargements of the 16 px renders. Tiny lockup previews are included for completeness; use the standalone mark at those sizes.
