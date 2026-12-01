# Rebuild the README media: cargo build --release && vhs demo.tape
Output docs/demo.gif
Require cargo

Set Shell bash
Set FontSize 15
Set Width 1200
Set Height 720
Set Padding 16
Set Theme { "name": "loopview", "background": "#111315", "foreground": "#D4D7DC", "cursor": "#111315", "black": "#111315", "brightBlack": "#8B929C", "white": "#D4D7DC", "brightWhite": "#FFFFFF", "red": "#E07070", "green": "#87AF87", "yellow": "#D7AF5F", "blue": "#5FAFAF", "magenta": "#B48EAD", "cyan": "#5FAFAF", "brightRed": "#E07070", "brightGreen": "#87AF87", "brightYellow": "#D7AF5F", "brightBlue": "#5FAFAF", "brightMagenta": "#B48EAD", "brightCyan": "#5FAFAF" }
Env COLORTERM "truecolor"

Hide
Type "clear && ./target/release/loopview --demo"
Enter
Sleep 1500ms
Show

# Flow: the pulse runs along the wire, then the selection moves down the table.
Sleep 4s
Screenshot docs/flow.png
Down
Sleep 1500ms
Down
Sleep 1500ms
Down
Sleep 1500ms
Down
Sleep 2s

# Tokens
Type "6"
Sleep 3s

# Queue
Type "0"
Sleep 3s

# Back to Flow
Type "1"
Sleep 2500ms
