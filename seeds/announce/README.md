# Announcer templates (spec §5.7)

One file per trigger. A TOML header between `---` lines, then the post body.

- `version`: bump when the copy changes; it is recorded with every post.
- `image`: `none`, `optional` or `auto`. v0.5 posts text only; `auto` and
  `optional` fall back to text.

Placeholders are `{{name}}`. A template that uses a name outside the list
below is refused when the announcer starts:

`cluster_tag`, `epoch_id`, `epoch_number`, `winner`, `outcome_line`, `t_leak`,
`attempts`, `attacker_score`, `defender_score`, `jason_name`, `jason_side`,
`jason_reign`, `previous_jason`, `report_url`, `reason`, `site_url`.

`cluster_tag` is `DEVNET / DRESS REHEARSAL · ` on every cluster except
mainnet-beta, where it is empty. The announcer refuses to send a rehearsal post
that does not start with it, any post over 280 characters, and copy that
promises returns (see `BANNED` in `crates/jlbrk-announce/src/template.rs`).

Copy rules: factual, short, about this arena only. No price talk, no "this
coin will run", no guaranteed prizes.
