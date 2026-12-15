# Nivo floating surfaces

Brief: keep the personalized account dashboard, give its overflow menu a
recognizable rounded silhouette and separate it from the account beneath.

Rose light reference tokens: background #FBF5F7, card #FFFFFF,
floating surface #F8F1F4, outline #DCCBD3, ink #211E30, accent #9C335E.
Floating and outline tones are derived from the selected palette in code,
including the dark, mint and iris variants. Segoe UI remains the UI family;
labels use 14 logical pixels, menu rows use a 48-pixel target.

Layout: right-align the menu to its source button, with 8 pixels of air.

    account row          [more]
                          8 px
                    ( note       )
                    ( move       )
                    ( ---------- )
                    ( remove     )

Shape roles: 8-pixel inner rows, 16-pixel cards and floating menus,
28-pixel dialogs, fully rounded action buttons. The menu radius is a
product customization of the Material 3 shape scale, not the baseline
4-pixel menu radius. A thin tonal edge and restrained shadow distinguish
the floating layer in both themes. Removal is separated with a divider.

Review: a generic white popup blended with white cards and borrowed egui's
default small corners. Use a palette-derived floating tone and explicit
menu shape instead. Keep the existing account composition and typography;
the visual emphasis belongs to the selected account, not to decoration.

References:
- https://developer.android.com/develop/ui/compose/designsystems/material3
- https://m3.material.io/styles/shape/corner-radius-scale
- https://m3.material.io/components/menus/specs
