<script lang="ts">
  import Chip from "./Chip.svelte";
  import ModIcon from "./ModIcon.svelte";
  import { i18n, t } from "../../lib/i18n.svelte";
  import { issueMessage, sortIssues } from "../../lib/mods";
  import type { ModIssue } from "../../lib/types";

  let { issues }: { issues: ModIssue[] } = $props();

  const kind = { error: "fail", warning: "warn", info: "info" } as const;
  const icon = { error: "fail", warning: "warn", info: "info" } as const;
</script>

<ul class="issues">
  {#each sortIssues(issues) as issue, i (i)}
    <li class={issue.level}>
      <Chip kind={kind[issue.level]}><ModIcon name={icon[issue.level]} size={14} />{t(`mods.level.${issue.level}`)}</Chip>
      <span class="text">{issueMessage(i18n.lang, issue)}</span>
    </li>
  {/each}
</ul>

<style>
  /* Two columns shared by all rows, so texts line up whatever the chip width. */
  .issues {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    gap: var(--s-2) var(--s-3);
    align-items: start;
    font-size: var(--fs-sm);
  }

  li {
    display: contents;
  }

  li :global(.chip) {
    justify-self: start;
  }

  .text {
    padding-top: 2px;
    color: var(--c-text-2);
  }

  .error .text {
    color: var(--c-text);
  }
</style>
