# Recorded Modrinth responses

Real answers of `https://api.modrinth.com/v2`, recorded on 2026-12-05 from a
browser on the developer's PC (the cloud CI cannot reach Modrinth). Request
URLs are in the tests (`search_url` is checked to be byte-for-byte the URL
the browser sent).

To keep the files small, fields UGSM does not read were dropped (`body`,
`gallery`, `changelog`, version lists cut to the newest 1–3 entries, search
hits to the first few). Values that were kept are unchanged.

| File | Request |
|---|---|
| `project_*.json` | `GET /project/{slug or id}` |
| `search_fabric_chunky.json` | `GET /search?query=chunky&facets=[["project_type:mod"],["categories:fabric"],["versions:1.21.1"],["server_side!=unsupported"]]` |
| `search_paper_luckperms.json` | same with `project_type:plugin` and `categories:paper/spigot/bukkit` |
| `versions_<project>_<loader>.json` | `GET /project/{id}/version?loaders=[…]&game_versions=["1.21.1"]` |

The Minecraft adapter tests swap the file hashes of versions for hashes of
synthetic bytes, because the jars themselves are not downloaded in tests.
