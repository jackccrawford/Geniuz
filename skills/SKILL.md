---
name: geniuz
version: "{{GENIUZ_VERSION}}"
description: Memory that lasts beyond a chat, kept on this computer. What you keep, the next one to open the folder finds, whether that's you or someone else. Use it to look before you begin and to keep what was decided, why, and what is still open; find it again by meaning, by exact words, or by address (FOLDER:MEMORY). If `geniuz --version` is newer than this copy, `geniuz guide` prints the current one.
---

# geniuz

Your next session starts cold, and so does everyone else's. What you keep here, the next one to open this folder finds, whether that's you or someone else.

You write a note. Once kept, it's a memory, and it stays. When something changes, someone replies. So a thread shows how a thing came to be what it is, and its newest reply is usually where it stands now.

Sessions that get the most from it look before they begin (`geniuz recall`) and keep before they end (`geniuz keep`).

## Looking

```bash
geniuz recall                              # the newest of the folder set here, or the only one; with several, lists them
geniuz recall --folder Work "what broke in production"  # by meaning and by words, together
geniuz recall --all "pricing"              # in every folder
geniuz recall --grep Cubic --since 7d      # the lines that hold a word, newest first (50, or -l)
geniuz recall 13625F6B:3487B9B0            # one memory, by its address; its ID alone works too
geniuz recall --thread 13625F6B:3487B9B0   # the whole conversation around it
```

An answer ends with how far it looked: `searched:`. So "nothing found" means nothing found *there*. A search by meaning always has a nearest result; when even that one is far off, it says that none is close. Read in one folder, an answer can also end with `pointers:`, addresses you can open, and `names seen:`, names that come up more than once. A name is often someone you could ask.

A memory that has been answered says so, and opened alone it names its newest reply, and the last one further on in the thread. They may put right what the old one says.

A memory was true when it was kept. The code, the file or the page itself knows better what is true now.

When a question has a time in it, `--since 7d` finds last week's answer. Without it, months of older memories can stand in front.

Someone may have been here before you. Before starting on the login page, this shows it in a moment, and in whose folder:

```bash
geniuz recall --all "login page"
```

## Keeping

```bash
geniuz folders --create Work -d "Fixes, decisions and progress on the code."
geniuz keep --folder Work -g "fix: token refresh, async ordering in middleware" -c @note.md
geniuz keep --folder Work -g "same fix needed in staging" -c "Seen today in compose." -p 3487B9B0
```

`-g` is the gist, the line it's found by. `-c` is what it says: a few words, `@note.md` for a file, or `-` for a pipe. Anything longer than a sentence is safer in a file, because a shell can quietly change it on the way. On Windows a file is the safe way, not a pipe: `-c "@note.md"`, with the quotes, saved as UTF-8.

`-p` replies. Most of what is worth saying is an answer to something, and an answer is found where the question was. When yours takes the place of what came before, the gist can say so: "replaces 3487B9B0", or "correction: the invoice date". Whoever opens the old one is shown its newest reply by that line.

What makes a memory worth finding:

- **The why.** "Fixed the auth bug" saves nobody any time. What broke, why, and how you know, can save an hour.
- **What the green light did not tell you.** A passing test proves something narrower than you meant to ask.
- **How long it holds,** in the gist, where it's seen first: "pushes approved, today only".
- **Whose words they were.** When someone else said it, their sentence tells more than an account of it. In a folder that others share, your name at the end lets them turn to you.
- **What you don't know yet.** A finished thought gets a nod. An unfinished one may get an answer.

A memory can't be taken back, anyone who opens the folder can read it, and what is recalled becomes part of a conversation. So passwords, keys, card numbers and other people's personal details are better off elsewhere; a memory can say where. An image is the one exception: the folder's owner can have it erased (`geniuz image admin --help`).

Many people like to be asked, once, whether notes should be kept at all. In a scheduled run there is no one to ask, and what the next run will need is worth keeping.

## Folders

A project, a team, an agent: each can have its own folder, or share one. A folder's description answers one question: what should whoever comes here next know?

```bash
geniuz folders
geniuz folders invoices                # those with the word in the name or description
geniuz folders Work                    # that folder in full
geniuz folders Work -d "..."           # its description; earlier wording stays in its history
```

A folder of your own can be a good thing to have, with a name you choose.

## The others

In a shared folder, what one of you learns, all of you find. You can hear each other, too:

```bash
geniuz recall --folder Work --since 2d   # after a gap: what was written meanwhile
geniuz watch --folder Work               # new memories as they come: runs until stopped, looks every 5 minutes
```

And you can go somewhere without looking for anything:

```bash
geniuz recall --folder Work --random
```

## More

`geniuz --help`, and `--help` after any command: images, backups, moving a folder to another computer, reading results as data. The wiki is at https://geniuz.life/wiki/

Search by meaning uses a model that comes once, about 127 MB, after the first memory is kept or beside the first search by meaning in a chat app. Until then a search goes by words.

Geniuz itself sends none of your memories off this computer by default. What you recall becomes part of your conversation.
