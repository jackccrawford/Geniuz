# Glossary

| Term | Meaning |
|---|---|
| Address | Two short IDs that open one memory from anywhere: `13625F6B:3487B9B0`, folder then memory. `keep` answers with one. |
| Agents, Shared | The two groups in Find's list of folders. A folder in a directory named `agents` is an agent's own; the rest are shared. |
| Allow list | The directories you added, where Geniuz looks for folders besides its own data directory. |
| Archive | Putting a folder away by moving it into `archive/`. It stays in the list, marked, and can be read by its name or by the address of a memory in it. A search that names no folder passes it by, nothing can be kept in it, and it can be restored. Nothing is deleted. |
| Backfill | Embedding memories that do not have one yet. |
| Capture | Loading existing files into memory in bulk. |
| Content | The full detail of a memory. |
| Embed helper | `geniuz-embed`, which keeps the model loaded between calls. |
| Embedding | Numbers representing a meaning, used to search by meaning. A memory has two, one for its words and one for its gist; an older one, or one kept while the model was unavailable, may have fewer until a search in its folder or `geniuz backfill` makes them. |
| Face | What stands beside a folder's name: one emoji its writer chose, or else a small mosaic of nine tiles laid out from the folder's ID, so every folder has a pattern of its own, which never changes. Either can be given one of eight colours in the dashboard. |
| Folder | A directory holding one `memory.db`, with its own permanent UUID, name and description. |
| Gist | The short line you find a memory by. |
| Harvest | What a recall's results point onward to, read from those memories. |
| Home | An agent's own folder, where it keeps what only it needs to carry forward. Listed under Agents. |
| Image | A picture kept with a memory, inside the folder's file. Up to five per memory; one image can be shown by many memories. |
| Keep | Saving a memory. `remember` still works as another name for it. |
| MCP | Model Context Protocol, a standard way for AI tools to call other programs. |
| Memory | One entry that Geniuz will not change: a gist, content, and optionally a parent. |
| My memory | The first folder, made by a Geniuz before 5.3.1 as `memory.db` at the root of the data directory. Geniuz 5.3.2 or later, or `geniuz folder move-first`, backs it up and gives it a directory named by its ID, like every other folder. A `memory.db` still at the root after that is a link to it (macOS and Linux) or a new folder an older Geniuz made (`geniuz folders` says so). It is one folder among the others: with several, `recall` reads it only when it is named (up to 5.4.3 it read My memory when nothing was). A fresh install has none. |
| Parent | The earlier memory that a memory replies to. |
| Pin | Putting a folder first in `geniuz folders`, and in what an AI is shown when there are many. |
| Recall | Searching your memories, by meaning and by their words together. With nothing to search for, it shows the newest. |
| Short ID | The first 8 characters of a UUID. A folder's short ID works anywhere its name does. |
| Station | The older name for a folder, from before Geniuz 4.0. |
| Story | An MCP tool that returns the method for telling a topic's story from the memories, each fact traced to its memory. |
| Thread | Memories linked by parent, such as a problem and its solution. |
| Unavailable | What a memory says of an image that is no longer kept, usually because its owner withdrew it. The memory's words remain. |
| Welcome | An MCP tool, and a prompt, for a person's first visit to Geniuz. |
| Withdraw | Erasing an image from a folder at its owner's word. The one removal Geniuz allows. |
