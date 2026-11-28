# Native frame layout

The window owns `Layout`; panel additions and removals supply branded `PanelId` values. Select no panel to show Conversation without changing the current Session. The rightbar occupant reports its presentation independently of whether a column track is reserved. The shell passes rendered slot children to `app_frame`; it owns pointer capture and feeds drag widths into the layout state.
