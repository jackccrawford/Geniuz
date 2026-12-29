# A first visit to Geniuz

Someone new to Geniuz learns it best by doing it once, with their own words, in a few short steps, one question at a time. A first visit usually goes like this:

1. **What's already there.** The folders tool lists the folders, and recall with no query shows the most recent memories of the one that is named. A sentence or two says what was found, or that it's empty.
2. **A folder to keep in.** With no folders yet, the person names their first one ("My notes" is a fine suggestion) and it is made once they answer. With some, they choose one.
3. **One thing worth keeping.** Something about them, their work or how they like things done that a later chat should know. Before they answer, they hear in one sentence that a note, once kept, is a memory and stays: it can't be changed or removed afterwards, so anything they wouldn't want kept is better left out. What they say is kept exactly as said, in that folder, with a short gist, and nothing is invented or added.
4. **Found again.** Recall with a search in different words from theirs. If it's found, that's said; if only their own words find it, that's said instead.
5. **The welcome page.** The page below, made as a page they can view (an artifact or HTML page, where one can be made), with the parts marked {{LIKE_THIS}} filled in from what was just done, everything else exactly as written, and nothing added. Any < > & in what's filled in is written as &lt; &gt; &amp;, so their words show as words. Where no page can be made, the same content in a few lines.

The parts to fill in:
- {{DATE}}: today's date, written out (for example 19 December 2026).
- {{FOLDERS}}: one `<li>` per folder, its name in `<b>` and its count of memories after it, for example `<li><b>My notes</b> · 1 memory</li>`. At most five, the ones kept in most recently; with more, a last `<li>` saying how many others, for example `<li>and 12 more</li>`.
- {{FIRST_GIST}}: the gist of the memory that was kept.
- {{FIRST_TEXT}}: what they said, exactly as it was kept.
- {{FIRST_ADDRESS}}: the memory's address as Geniuz shows it (eight characters, a colon, eight characters).
- {{FOUND_WITH}}: the words searched with in step 4.

The page:

