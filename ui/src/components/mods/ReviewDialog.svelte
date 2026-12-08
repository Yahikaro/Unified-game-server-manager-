<script lang="ts">
  import Dialog from "./Dialog.svelte";
  import IssueList from "./IssueList.svelte";
  import Notice from "./Notice.svelte";
  import { i18n, t } from "../../lib/i18n.svelte";
  import { errorMessage, isBlocked, keyStr, type ReviewData, type ReviewRequest } from "../../lib/mods";
  import type { ApplyOutcome } from "../../lib/types";

  // Every change to a server's mods goes through here: show the plan,
  // its consequences and the safety net, then apply and report the outcome.
  let { request, onclose }: { request: ReviewRequest; onclose: (changed: boolean) => void } = $props();

  let data = $state<ReviewData | null>(null);
  let failure = $state<string | null>(null);
  let applying = $state(false);
  let outcome = $state<ApplyOutcome | null>(null);

  $effect(() => {
    request
      .load()
      .then((d) => (data = d))
      .catch((e) => (failure = errorMessage(i18n.lang, e)));
  });

  // A collection for another game: nothing else in the plan matters.
  const targetBlocked = $derived(!!data && isBlocked(data.target_issues ?? []));
  const blocked = $derived(!!data && (isBlocked(data.plan.issues) || isBlocked(data.target_issues ?? [])));
  const empty = $derived(!!data && data.plan.ops.length === 0);

  async function apply() {
    applying = true;
    try {
      outcome = await request.apply();
    } catch (e) {
      failure = errorMessage(i18n.lang, e);
    } finally {
      applying = false;
    }
  }

  const close = () => onclose(outcome !== null);
</script>

<Dialog title={request.title} onclose={close} busy={applying} wide>
  {#if outcome}
    <Notice
      kind={outcome.status === "applied" ? "ok" : outcome.status === "rolled_back" ? "warn" : "fail"}
      icon={outcome.status === "rolled_back" ? "undo" : undefined}
      role="status"
    >
      <p class="lead">{t(`mods.review.outcome.${outcome.status}`)}</p>
        {#if outcome.status === "applied"}
          <p>{t("mods.review.outcome.ops", { n: outcome.ops_applied })}</p>
        {:else}
          <p>{t("mods.review.outcome.reason", { error: errorMessage(i18n.lang, outcome.error_code) })}</p>
        {/if}
        <p class="path selectable">{t("mods.review.outcome.backup", { path: outcome.backup_dir })}</p>
    </Notice>
  {:else if failure}
    <Notice kind="fail" role="alert"><p>{failure}</p></Notice>
  {:else if !data}
    <p class="loading" role="status">{t("mods.review.preparing")}</p>
  {:else}
    {#if data.target_issues?.length}
      <section>
        <h3>{t("mods.collections.target_title")}</h3>
        <IssueList issues={data.target_issues} />
      </section>
    {/if}

    {#if !targetBlocked}
    <section>
      <h3>{t("mods.review.files")}</h3>
      {#if empty}
        <p>{t("mods.review.no_ops")}</p>
      {:else}
        <ol class="ops">
          {#each data.plan.ops as op, i (i)}
            <li>
              <span class="verb {op.op}">{t(`mods.review.op.${op.op}`)}</span>
              {#if op.op === "put"}
                <code class="selectable" title={op.sha256}>{op.to}</code>
              {:else if op.op === "remove"}
                <code class="selectable">{op.path}</code>
              {:else if op.op === "rename"}
                <code class="selectable">{op.from}</code><span class="arrow" aria-hidden="true">→</span><code class="selectable">{op.to}</code>
              {:else}
                <details>
                  <summary><code>{op.path}</code></summary>
                  <pre class="selectable">{op.contents}</pre>
                </details>
              {/if}
            </li>
          {/each}
        </ol>
      {/if}
    </section>

    {#if data.kept_manual?.length}
      <section>
        <h3>{t("mods.collections.kept_manual_title")}</h3>
        <p>{t("mods.collections.kept_manual_body")}</p>
        <ul class="kept">
          {#each data.kept_manual as k (keyStr(k))}<li>{data.names?.[keyStr(k)] ?? k.project}</li>{/each}
        </ul>
      </section>
    {/if}

    <section>
      <h3>{t("mods.review.issues")}</h3>
      {#if data.plan.issues.length}
        <IssueList issues={data.plan.issues} />
      {:else}
        <p>{t("mods.review.no_issues")}</p>
      {/if}
    </section>

    <Notice icon="shield"><p>{t("mods.review.safety")}</p></Notice>
    {/if}
    {#if blocked}
      <Notice kind="fail" role="alert"><p>{t("mods.review.blocked")}</p></Notice>
    {/if}
  {/if}

  {#snippet actions()}
    {#if outcome || failure}
      <button class="btn primary" onclick={close} data-autofocus>{t("mods.review.close")}</button>
    {:else}
      <button class="btn" onclick={close} disabled={applying}>{t("mods.review.cancel")}</button>
      <button class="btn primary" onclick={apply} disabled={!data || blocked || empty || applying}>
        {applying ? t("mods.review.applying") : t("mods.review.apply")}
      </button>
    {/if}
  {/snippet}
</Dialog>

<style>
  section {
    display: grid;
    gap: var(--s-2);
  }

  h3 {
    font-size: var(--fs-sm);
    font-weight: 600;
    color: var(--c-text);
  }

  .loading {
    color: var(--c-text-3);
  }

  .ops {
    list-style: none;
    margin: 0;
    padding: var(--s-2) var(--s-3);
    max-height: 220px;
    overflow: auto;
    display: grid;
    gap: var(--s-1);
    border-radius: var(--r-control);
    background: var(--c-bg);
    border: 1px solid var(--c-line);
  }

  .ops li {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: var(--s-2);
    font-size: var(--fs-sm);
  }

  .verb {
    flex: none;
    min-width: 7.5em;
    font-weight: 500;
    color: var(--c-text-2);
  }

  .verb.put {
    color: var(--c-ok);
  }

  .verb.remove {
    color: var(--c-danger);
  }

  code,
  pre {
    font-family: var(--f-mono);
    font-size: var(--fs-xs);
    color: var(--c-text);
    word-break: break-all;
  }

  pre {
    margin: var(--s-1) 0 0;
    white-space: pre-wrap;
    color: var(--c-text-2);
  }

  summary {
    cursor: pointer;
  }

  .arrow {
    color: var(--c-text-3);
  }

  .kept {
    margin: 0;
    padding-left: var(--s-5);
    color: var(--c-text);
  }

  .lead {
    font-weight: 600;
  }

  .path {
    font-family: var(--f-mono);
    font-size: var(--fs-xs);
    color: var(--c-text-2);
    word-break: break-all;
  }
</style>
