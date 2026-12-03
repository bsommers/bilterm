# Chapter 18: Mouse Selection and Clickable URLs

This chapter covers selecting text with the mouse in a pane, and what happens when you click a URL.

## Selecting text

| Gesture | Result |
|---------|--------|
| Drag with the left button | Stream selection, staged on release. With `copy_on_select = true` (default) it is copied to the clipboard right away. |
| Double click | Select the word under the pointer. |
| Triple click | Select the line under the pointer. |
| `Alt` + drag | Rectangular (block) selection. |
| `Shift` + click | Extend the current selection to the pointer. |
| `Enter`, `y`, `Ctrl+C` | Copy the staged selection (needed when `copy_on_select = false`). |
| `Esc` | Clear the selection. |

A selection that crosses a soft-wrapped row (a long line the terminal wrapped at the pane edge) copies as one line: no newline is inserted where the terminal wrapped it. Rows that really end in a newline are still joined with a newline.

### Programs that use the mouse

When the program in a pane turns on mouse reporting (vim with `mouse=a`, htop, tmux, many TUIs), plain clicks and drags go to that program. Hold `Shift` (or `Alt` for a block) to select in bilterm instead. Which modifiers do this is set by `mouse_select_override` (`shift_alt`, `shift`, `alt`, `off`). The same rule applies to URL clicks below: inside a mouse-reporting program, `Shift`+click a URL to select and open it.

## Clickable URLs

bilterm finds `http://`, `https://`, `file://` and `mailto:` URLs in the visible pane text.

| Gesture | Result |
|---------|--------|
| Left click on a URL | Selects the whole URL and opens it in your default browser. |
| Right click on a URL | Opens a small menu: **Open in default browser**, **Open in** each installed browser, **Copy URL**. |
| `Ctrl` + left click on a URL | Copies the URL to the clipboard (unchanged). |
| Drag that starts on a URL | A normal drag selection. Nothing is opened. |
| Double / triple click on a URL | Word / line selection. The browser opens once, from the first click. |

What counts as the URL:

- A URL that wraps onto the next row is detected whole, and the selection covers every row it touches. Copy it with `Enter`, `y` or `Ctrl+C` and you get one line.
- Trailing sentence punctuation is dropped: in `(see https://example.com/a).` the URL is `https://example.com/a`.
- Brackets are kept only when balanced inside the URL, so `https://en.wikipedia.org/wiki/Rust_(programming_language)` keeps its closing paren.
- The URL ends at a space, a quote, `<`, `>`, a backtick or any non-ASCII character.

The URL menu is keyboard driven too: `Up`/`Down` (or `j`/`k`) move, `Enter` runs the selected row, `1`..`9` run a row directly, `Esc` or a click outside closes it.

### Installed browsers

The menu lists browsers found on the machine where the browser will open:

- Linux and other Unix: well-known programs on `PATH` (`firefox`, `google-chrome`, `chromium`, `brave-browser`, `microsoft-edge`, `vivaldi`, `opera`, `librewolf`, `epiphany`, `konqueror`, `qutebrowser`).
- macOS: well-known apps in `/Applications` or `~/Applications` (Safari, Firefox, Google Chrome, Chromium, Brave Browser, Microsoft Edge, Arc, Vivaldi, Opera, Orion), opened with `open -a`.
- Windows: well-known install paths under `Program Files`, `Program Files (x86)` and `%LOCALAPPDATA%` (Edge, Firefox, Chrome, Brave, Vivaldi, Opera).

The default browser is opened with `xdg-open` (Linux), `open` (macOS) or `rundll32 url.dll,FileProtocolHandler` (Windows). `mailto:` links offer only the default handler and **Copy URL**.

### Commands

Every gesture has a command, so the same thing works from the keyboard, the palette, `bilterm ctl` and MCP (`wm.command`):

| Command | Does |
|---------|------|
| `:open-url` | Open the selected URL, or the URL under the copy-mode cursor, in the default browser. |
| `:open-url firefox` | The same, in an installed browser by id (`firefox`, `chrome`, `chromium`, `brave`, `edge`, `safari`, `vivaldi`, `opera`, ...). |
| `:open-url [browser] <url>` | Open a given URL. `default` names the default browser. |
| `:url-menu [url]` | Open the URL menu for the selected URL (or the given one). |
| `:url-menu next` / `prev` / `pick [N]` / `close` | Drive the menu. |

Over the API (`wm.command`, MCP) opening a browser is a host-side effect, so `:open-url` and `:url-menu pick` are refused unless `[api] allow_config_write = true`, like `:web external`.

### Settings

In `config.toml`:

```toml
[browser]
# What a left click on a URL does: "open" (select and open, default), "select" (select only), "off".
url_click = "open"
# "none" (a plain click acts on URLs, default) or "shift" (only Shift+click does).
url_click_modifier = "none"
# Browser a click opens with: an id from the menu ("firefox", "chrome", ...); empty = system default.
url_browser = ""
```

`url_click = "off"` also turns off the right-click URL menu (right click pastes everywhere again). `BILTERM_NO_BROWSER=1` in the environment stops bilterm from launching any browser (the status line reports the error).

### Thin client and remote hosts

With `bilterm --thin` or `bilterm --remote HOST`, the browser opens on the machine you are sitting at, not on the host:

- The thin client tells the host which browsers it has (`ClientInfo.browsers`) and offers the `open_url` capability.
- Your click is applied by the host as usual (selection, menu), then the host sends an `OpenUrl` message to the client that clicked. The client checks the URL again and opens it with its own default browser or one of its own detected browsers. A browser id from the host only selects from the client's own list; it is never run as a program name.
- The client opens a URL only within 10 seconds of a click or key press you made, so a host can never open browser windows on its own.
- An older thin client without `open_url` gets a status message instead, and nothing opens on the host. Select the URL and copy it.

`bilterm attach` (the per-pane attach client) does not open URLs.

## Security

- The URL is always passed as a single argument to the opener; no shell is involved, so `&`, `;`, `$(...)` in a URL are just characters.
- Only `http`, `https`, `file` and `mailto` URLs are opened. URLs with spaces, quotes or control characters, URLs starting with `-`, and URLs over 8 KiB are refused.
- Program output alone never opens a browser: an open needs your click, key, command, or an allowed API call.

## Limits

- Detection looks at the visible rows only. A URL that starts above the top of the view is found once it is scrolled fully into view.
- `OSC 8` hyperlinks: the VT engine (`vt100-ctt`) does not record which cells an `OSC 8` link covers, so clicking the link text opens it only when the text itself is a URL. `:links` still copies the most recent `OSC 8` target.
