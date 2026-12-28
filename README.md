# Remarkable

An MCP server for a reMarkable tablet's library, as synced to
[rmfakecloud](https://github.com/ddvk/rmfakecloud). It runs beside rmfakecloud
and talks to its web API over loopback, so it never touches rmfakecloud's
storage.

| Tool | What It Does |
| --- | --- |
| `list_documents` | Lists documents with their folder, kind, last change and size, filtered by text or folder. |
| `read_document` | Returns typed text as Markdown and highlighted passages, page by page. |
| `render_page` | Draws a page as a PNG: handwriting and highlights, over the PDF page for a PDF. |
| `upload_document` | Puts a PDF or EPUB on the tablet. |
| `upload_markdown` | Turns Markdown into an EPUB to read, or a PDF with a notes column to mark up, and puts it on the tablet. |
| `create_folder` | Creates a folder beneath an existing one. |
| `move_to_folder` | Moves a document or folder into another folder or to the top level. |
| `rename` | Renames a document or folder. |
| `move_to_trash` | Moves a document or folder to the tablet's trash, where it can be restored. |

Pages are read from the `.rm` version 6 format that firmware 3.0 and later
writes. The parser follows [rmscene](https://github.com/ricklupton/rmscene),
whose test files, under its MIT licence, are in `tests/fixtures/rmscene`.

## Limits

- `render_page` does not draw typed text, or an EPUB's text, which the tablet
  lays out itself.
- Strokes anchored to typed text are drawn where they were written, not moved
  with the text.
- Pages written before firmware 3.0 are refused by name.
- Nothing is deleted outright: rmfakecloud's own delete erases a document with
  no trash, and leaves a deleted folder's contents orphaned.

PDF briefs are laid out with [Typst](https://typst.app) and PDF pages are drawn
with MuPDF's `mutool`. The Nix package puts both on the server's `PATH`.

## Sheets

`sheets/` holds the Typst sources of the drawing and handwriting practice sheets
in the tablet's `Sheets` folder. The dev shell provides their fonts, Andika,
Bad Script and Playwrite GB J:

```sh
nix develop -c typst compile --input scale=20 sheets/drawing.typ drawing.pdf
nix develop -c typst compile --input mode=cursive sheets/practice.typ practice.pdf
```

`scale` is any drawing scale, such as 5, 20 or 50, and `mode` is `capitals`,
`cursive` or `cyrillic`.

## Running

The server reads `REMARKABLE_MCP_SETTINGS_FILE`:

```toml
[rmfakecloud]
base_url = "http://127.0.0.1:3002"

[http]
listen_address = "127.0.0.1:3003"
host = "mcp.remarkable.aksel.biz"
trusted_proxy_address = "127.0.0.1"
identity_header = "X-Caller-Identity"
allowed_identities = ["aydin"]
```

It takes the rmfakecloud account from the systemd credentials
`rmfakecloud-username` and `rmfakecloud-password`. It only answers the proxy at
`trusted_proxy_address`, which must authenticate callers and name them in
`identity_header`.

```sh
nix develop -c cargo test
nix build
```
