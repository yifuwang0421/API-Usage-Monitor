# UI Design Standard

This document defines the UI rules for this app. Read it before changing any frontend UI, chart, card, layout, or visual token.

The product should feel like a compact desktop tool: minimal, professional, restrained, modern, and information-dense. Do not turn it into a web dashboard, marketing page, or decorative analytics screen.

## Design Principles

- Prefer dense but readable tool surfaces.
- Use quiet hierarchy: strong numbers, lighter labels, restrained metadata.
- Use blue, teal, gray, black, and white as the main palette.
- Use vendor brand colors only as small accents.
- Avoid decorative gradients, heavy shadows, 3D effects, loud illustrations, or oversized dashboard charts.
- Keep controls and content aligned to a desktop-app rhythm.
- Preserve data readability over visual novelty.

## Source Files

Use these files as the source of truth:

- `src/styles/global.css`: design tokens, theme colors, radius, typography, chart colors.
- `src/styles/app.css`: layout, card, settings, metric, quota, and chart container styles.
- `src/components/Charts.tsx`: quota rings, sparklines, and monthly token bar charts.
- `src/components/VendorCard.tsx`: vendor card layout, quota layout, and balance/cost/chart grouping.
- `src/types.ts`: vendor metadata and brand colors.

## Tokens

Use CSS variables from `global.css`. Do not hardcode replacement values unless you are adding a new token.

### Light Theme

```css
--bg: #F3F6F8;
--bg-elev: #FAFBFC;
--bg-card: #FFFFFF;
--border: #DDE5EA;
--border-strong: #C9D4DD;
--text: #111827;
--text-dim: #667085;
--text-faint: #98A2B3;
--accent: #2563EB;
--accent-light: #EAF2FF;
--ok: #059669;
--warn: #D97706;
--err: #DC2626;
--radius: 14px;
--radius-sm: 9px;
--radius-lg: 16px;
```

### Dark Theme

```css
--bg: #111315;
--bg-elev: #171A1D;
--bg-card: #1C2024;
--border: #2A3036;
--border-strong: #3A424A;
--text: #E8EDF2;
--text-dim: #9AA4AF;
--text-faint: #64707C;
--accent: #3B82F6;
--accent-light: #172B45;
--ok: #10B981;
--warn: #F59E0B;
--err: #EF4444;
--radius: 14px;
--radius-sm: 9px;
--radius-lg: 16px;
```

### Shadows

Use weak shadows only:

```css
--shadow-sm: 0 4px 14px rgba(15, 23, 42, 0.035);
--shadow: 0 10px 24px rgba(15, 23, 42, 0.045);
```

Do not add heavy elevation, glow, floating panels, or multiple nested shadows.

## Typography

- Use `--sans` for UI text.
- Use `--mono` for numbers, timestamps, percentages, token values, balances, and chart labels.
- Keep `letter-spacing: 0`. Do not use negative letter spacing.
- Labels should be small and light: usually `10px` to `11px`, `var(--text-dim)` or `var(--text-faint)`.
- Primary numbers should be larger and heavier: usually `18px` to `22px`, `font-weight` around `700`.
- Body UI text should stay compact: usually `12px` to `13px`.

## Layout

The app is a desktop utility, not a webpage.

- Keep the titlebar height at `38px`.
- Keep dashboard body padding close to `12px 16px 14px`.
- Use a compact topbar with status metadata.
- Use a responsive card grid:

```css
grid-template-columns: repeat(auto-fit, minmax(min(100%, 420px), 1fr));
gap: 10px;
align-items: start;
```

Cards should adapt to window width. Wide windows may show multiple columns; narrow windows should return to one column.

## Cards

Vendor cards are the main surface.

- Use `background: var(--bg-card)`.
- Use `border: 1px solid var(--border)`.
- Use `border-radius: var(--radius-lg)`.
- Use `box-shadow: var(--shadow-sm)`.
- Use `padding: 13px 14px 14px`.
- Do not nest cards inside cards unless the inner surface is a real metric/control group.
- Avoid thick shadows and strong borders.

### Vendor Accent Stripe

Each vendor card has a small left accent stripe.

```css
left: 0;
top: 14px;
bottom: 14px;
width: 2px;
border-radius: 0 999px 999px 0;
background: var(--logo-color, var(--accent));
```

Rules:

- The stripe must use the vendor's `brand_color`.
- Keep the stripe subtle. Do not widen it above `2px` without explicit design approval.
- Keep the stripe height aligned with the card radius and card padding.
- Do not use gradients or shadows on the stripe.

## Vendor Colors

Vendor colors live in `VENDOR_META` in `src/types.ts`. Use those values for:

- logo accents
- the left vendor stripe
- single-series chart accents where applicable
- small status or brand cues

Do not let vendor colors dominate the card. The base UI remains blue, teal, gray, black, and white.

## Quota Rings

Use quota rings only for quota progress such as `5h 剩余限额` and `周剩余限额`.

Rules:

- Use a full donut ring, not a semicircle.
- Start at 12 o'clock and draw clockwise.
- Treat the full ring as `100%`.
- Show remaining quota, not used quota.
- Use green when remaining quota is above `20%`.
- Use red when remaining quota is `20%` or below.
- Use the SVG renderer in ECharts to reduce jagged edges at small sizes.
- Do not show tick marks, legends, center text, shadows, gradients, or 3D effects.

Layout:

- Ring on the left.
- Text stack on the right.
- Text order: title, percentage, reset time.
- Use exact titles: `5h 剩余限额` and `周剩余限额`.
- Emphasize the percentage with mono numbers and heavier weight.

## Monthly Token Bar Charts

Use the monthly bar chart as a compact embedded chart, not a standalone analytics panel.

Rules:

- Title: `当月每日 Token 消耗`.
- Show every day in the current month: 30 or 31 bars.
- Use vertical bars.
- Keep bars thin: `barWidth: "36%"`, `barMaxWidth: 6`.
- Use slight top radius only.
- For stacked bars, lower segments must not have rounded top corners when another segment sits above them.
- Keep only very light horizontal grid lines.
- Do not show vertical grid lines.
- Do not add legends, markers, peak dots, gradients, shadows, or decorative annotations.

### X Axis

- Format dates as `DD/MM`.
- Keep labels sparse to avoid crowding.
- Preserve `hideOverlap: true`.

### Y Axis

- The minimum visible tick interval is `1M`.
- Do not show `K`-level axis labels or grid intervals.
- If the max value is `4M`, show four major horizontal intervals: `1M`, `2M`, `3M`, and `4M`.
- For larger values, use clean intervals such as `2M`, `5M`, `10M`, or higher.
- Use integer `M` and `B` labels.
- Keep left chart spacing compact. Current grid is:

```ts
grid: { left: 30, right: 10, top: 8, bottom: 24, containLabel: false }
```

Do not increase the left gutter unless labels are visibly clipped.

## Tooltips

Tooltips should feel like a small desktop inspector.

- Use `--tooltip-bg`.
- Use `1px` border from `--border`.
- Use `8px` radius.
- Use compact padding.
- Use mono for numeric values.
- Do not add heavy shadow.
- Do not use chart legends when tooltip rows can explain series values.

## Responsive Behavior

When changing layout, test at narrow, medium, and wide desktop widths.

Required behavior:

- Cards stay readable at narrow widths.
- Cards expand into multiple columns on wide windows.
- Chart labels do not clip.
- Long numbers remain inside their container.
- Quota cards keep ring and text aligned.
- Settings rows wrap cleanly when needed.

## Interaction Style

- Hover states should be subtle.
- Use `var(--accent-light)` for light hover backgrounds.
- Keep transitions short: about `0.1s` to `0.18s`.
- Do not add bouncy motion, large transforms, or animated chart decorations.

## Anti-Patterns

Do not introduce:

- marketing-style hero sections
- large dashboard chart panels
- saturated multicolor palettes
- thick shadows or glowing borders
- gradients in bars, quota rings, cards, or page backgrounds
- 3D charts
- chart legends for compact charts
- decorative icons where text or existing logos are enough
- negative letter spacing
- fixed card widths that break window resizing
- axis labels that overlap or get clipped

## Change Checklist

Before finishing a UI change:

1. Verify the change uses existing CSS variables.
2. Check light and dark theme tokens if you add a color.
3. Confirm card radius, borders, and shadows stay restrained.
4. Confirm vendor color appears only as a small accent.
5. Check quota rings still use full clockwise donuts with the correct red/green threshold.
6. Check monthly bar charts still use `DD/MM`, `1M` minimum y-axis interval, and thin bars.
7. Resize the window and confirm cards reflow without clipped text or charts.
8. Run `npm.cmd run build` when you change TypeScript, React, or chart configuration.

