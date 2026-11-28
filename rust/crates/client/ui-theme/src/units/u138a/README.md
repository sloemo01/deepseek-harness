# Native theme settings

`ThemeSettings::from_value` reads the Host's `theme` settings section without changing persisted keys. A GPUI shell should resolve the theme after loading those settings and registering the embedded Montserrat fonts, and publish `ResolvedTheme::theme` as the existing prelude theme global. Apply changes again when the Host section or OS appearance changes. Terminal typography is carried separately from the common theme; the terminal integrator reads `terminal_family` and `terminal_size` from the same resolution.

`DICTIONARIES` carries all eight `settings.theme` dictionaries; register them with the locale runtime as one contribution. Theme settings affect presentation, not Session data or model requests.
