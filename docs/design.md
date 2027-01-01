# Design system

Roomio looks like a drafting table: quiet neutral chrome, ink for what you read,
and tape-measure yellow for the one thing you are holding.

- **Yellow means "active"**: the held tool, the chosen segment, the selection.
  Never use it for decoration. Text on yellow is always ink. Thin lines on the
  canvas use `accent_line`, because yellow disappears on white.
- **Ink buttons** are the single main action of a view. Everything else is outlined.
- **Three type sizes**: label 12, body 13, title 15. Hierarchy comes from weight
  and colour first.
- **4 px rhythm** through `space::*`; control heights through `chrome::*`.
- **Controls are 32 px high** (`chrome::CONTROL`). Make them with `roomio_ui::button` and
  `roomio_ui::input`, not with `gpui-component` directly.
- **A hand cursor means "click me"**. `gpui-component` shows an arrow instead, so also use
  `roomio_ui::switch`, `menu_item` and `check_item`, and `.cursor_pointer()` on your own.
- **Words**: buttons say what happens ("Save version"), hints say what to do
  next ("Click to place the first corner").
- Generic controls come from `gpui-component`; `set_dark` maps our palette on
  to its theme. Only add a component here when it is used twice.

Contrast is enforced by a test in `tokens.rs`. To look at everything:

```sh
cargo run -p roomio-ui --example gallery --features testing [-- --dark | --shot out.png]
```

The icon source is `crates/roomio-ui/assets/icon.svg`; after editing it run
`cargo run -p roomio-ui --example export_icons`.
