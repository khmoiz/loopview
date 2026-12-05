# Rebuild the README media: cargo build --release && vhs demo.tape
# Every name and number on screen comes from the built-in demo board and is made up.
Output docs/demo.gif
Require cargo

Set Shell bash
Set FontSize 15
Set Width 1200
Set Height 720
Set Padding 16
Set Theme { "name": "loopview", "background": "#111315", "foreground": "#D4D7DC", "cursor": "#111315", "black": "#111315", "brightBlack": "#8B929C", "white": "#D4D7DC", "brightWhite": "#FFFFFF", "red": "#E07070", "green": "#87AF87", "yellow": "#D7AF5F", "blue": "#5FAFAF", "magenta": "#B48EAD", "cyan": "#5FAFAF", "brightRed": "#E07070", "brightGreen": "#87AF87", "brightYellow": "#D7AF5F", "brightBlue": "#5FAFAF", "brightMagenta": "#B48EAD", "brightCyan": "#5FAFAF" }
Env COLORTERM "truecolor"

# The splash shows for one second at start; begin the recording inside it.
Hide
Type "clear && sleep 0.3 && ./target/release/loopview --demo"
Enter
Sleep 400ms
Show
Sleep 1200ms

# Flow: where every card is, what is stuck and why. The selection walks the table.
Sleep 1500ms
Screenshot docs/screens/flow.png
Down
Sleep 1200ms
Down
Sleep 1200ms
Down
Sleep 2s

# Cards: worst first, with the selected card's trail, models, tokens and cost.
Type "3"
Sleep 3s
Screenshot docs/screens/cards.png

# Fails: why reviews reject work.
Type "5"
Sleep 3s
Screenshot docs/screens/fails.png

# Tokens: where the spend goes.
Type "6"
Sleep 3s
Screenshot docs/screens/tokens.png

# Sessions: one row per agent session, with its health. Enter opens one session's requests.
Type "S"
Sleep 3s
Screenshot docs/screens/sessions.png
Enter
Sleep 2s
Screenshot docs/screens/session-detail.png
Backspace

# Back to Flow
Type "1"
Sleep 2500ms
