<script lang="ts">
  import Chip from "./Chip.svelte";
  import { t } from "../../lib/i18n.svelte";
  import type { Side } from "../../lib/types";

  let { side }: { side: Side } = $props();
</script>

<Chip kind={side} title={t(`mods.side_hint.${side}`)}>
  {t(`mods.side.${side}`)}<span class="sr-only">. {t(`mods.side_hint.${side}`)}</span>
</Chip>
