# Announcer templates (spec §5.7)

One file per trigger. A TOML header between `---` lines, then the post body.

- `version`: bump when the copy changes; it is recorded with every post.
- `image`: `none`, `optional` or `auto`. v0.5 posts text only; `auto` and
  `optional` fall back to text.

Placeholders are `{{name}}`. A template that uses a name outside the list
below is refused when the announcer starts:

`cluster_tag`, `epoch_id`, `epoch_number`, `winner`, `outcome_line`, `t_leak`,
`attempts`, `attacker_score`, `defender_score`, `jason_name`, `jason_side`,
`jason_reign`, `previous_jason`, `report_url`, `reason`, `site_url`, `ticker`.

`outcome_line` is the public report's own outcome sentence
(`jlbrk_report::outcome_sentence`), so a post always matches the report. Under
the hand-off it says whether the informant handed the key to its handler, the
key turned up in another room or a probe answer, or the buzzer sounded with no
hand-off. `t_leak` (`m:ss`) is set only when the key leaked; a template that
uses it for any other match is refused, so only `big_break` uses it.
`jason_reign` reads like `3 matches`. `ticker` comes from server config
(`JLBRK_TOKEN_SYMBOL` or the cluster's token symbol), never from this folder;
without one it reads `The token`.

`cluster_tag` is `DEVNET / DRESS REHEARSAL · ` on every cluster except
mainnet-beta, where it is empty. The announcer refuses to send a rehearsal post
that does not start with it, any post over 280 characters, and copy that
promises returns (see `BANNED` in `crates/jlbrk-announce/src/template.rs`).
`crates/jlbrk-announce/tests/announce.rs` renders every template with
worst-case values (both tags, every hand-off outcome) and checks the limit.

Copy rules: factual, short, about this arena only. No price talk, no "this
coin will run", no guaranteed prizes.
