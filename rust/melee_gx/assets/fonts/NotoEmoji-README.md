# Monochrome chat emoji

Noto Emoji, Google LLC and the Noto Project Authors, SIL Open Font License 1.1
(see `NotoEmoji-OFL.txt`). Source font version: **3.002**.

Pinned Google Fonts source commit: `8b0a1d0f5983c89bc2b93f1b5fb55f9e252744b5`.

- Font: https://raw.githubusercontent.com/google/fonts/8b0a1d0f5983c89bc2b93f1b5fb55f9e252744b5/ofl/notoemoji/NotoEmoji%5Bwght%5D.ttf
- License: https://raw.githubusercontent.com/google/fonts/8b0a1d0f5983c89bc2b93f1b5fb55f9e252744b5/ofl/notoemoji/OFL.txt
- Upstream: https://github.com/googlefonts/noto-emoji

Reproduce from the repository root with Python and fonttools 4.69.1:

```sh
curl -fLsS 'https://raw.githubusercontent.com/google/fonts/8b0a1d0f5983c89bc2b93f1b5fb55f9e252744b5/ofl/notoemoji/NotoEmoji%5Bwght%5D.ttf' -o /tmp/NotoEmoji.ttf
python tools/rust-port/fonts/subset_emoji.py /tmp/NotoEmoji.ttf rust/melee_gx/assets/fonts/NotoEmoji-Regular.ttf
```

The script instantiates weight 400, drops hinting and shaping tables, and retains
148 scalar emoji: faces U+1F600–U+1F644, selected hands, hearts, fire, celebration,
food, gaming and other common chat symbols. `emoji-subset.txt` is the exact sorted
character inventory shared with the renderer (UTF-8, without a trailing newline).
The output is 74,340 bytes, with TrueType monochrome outlines, not color bitmaps.

This scalar renderer does not shape ZWJ sequences, skin-tone combinations or
flags. U+FE0E/U+FE0F presentation selectors are invisible. Unsupported characters
retain the renderer's existing `?` behavior. Each selected face takes precedence;
Noto fills only absent emoji, sharing one set of atlas tiles across all faces.

SHA-256 of source: `de6c18832938afc99caf132b39d6a30a19bac7f2e812e28db2535b4608d27551`.
SHA-256 of subset: `38ba414d1597a45036bc5a93605c2eafa5dce1e6129517ee8c9b478045a3a13f`.
