# Changes made for Wedjat

This is `outlook-pst` 1.2.0 (MIT licence, see `LICENSE`), without its examples. Changed places are marked with
`Wedjat:` in the source.

- **Properties of the type "object" are recognised.** They ended the list of properties, so attached messages could not
  be read.
- **Attached messages are looked up below their attachment,** and read after the file is unlocked (it waited for itself
  forever otherwise).
- **Attachments can be opened from any message** (`Message::open_attachment`), also from attached ones.
- **Files from other programs can be read:** a zero free count in a heap page, messages without a sub-node tree, and
  single unreadable properties or tables no longer make messages unreadable.
- **Offline copies (OST) can be read,** those of the same format version and those of Outlook 2013 and later (format
  version 36: pages of 4096 bytes, compressed blocks of up to 64 KB). The latter can't be changed.
- **Damaged sizes are errors** instead of a crash.
- **Lists of GUIDs are read** without a count in front, which they don't have.
