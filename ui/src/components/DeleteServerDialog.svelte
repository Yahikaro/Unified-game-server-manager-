<script lang="ts">
  // Confirmation for removing a server: from the list only, or with its files.
  import ConfirmDialog from "./ConfirmDialog.svelte";
  import { api, isCommandError } from "../lib/api";
  import { t } from "../lib/i18n.svelte";
  import { servers } from "../lib/servers.svelte";

  let { serverId, name, ondone, oncancel }: { serverId: string; name: string; ondone: () => void; oncancel: () => void } = $props();

  let deleteFiles = $state(false);
  let busy = $state(false);
  let error = $state<string | null>(null);

  async function confirm() {
    busy = true;
    error = null;
    try {
      await api.deleteServer(serverId, deleteFiles);
      await servers.refresh();
      ondone();
    } catch (e) {
      error = isCommandError(e) ? t(`errors.${e.code}`, { message: e.message }) : t("errors.generic", { message: String(e) });
    } finally {
      busy = false;
    }
  }
</script>

<ConfirmDialog
  title={t("server.delete.title", { name })}
  confirmLabel={deleteFiles ? t("server.delete.confirm_files") : t("server.delete.confirm_list")}
  tone="danger"
  {busy}
  onconfirm={confirm}
  {oncancel}
>
  <label class="check">
    <input type="checkbox" bind:checked={deleteFiles} />
    <span>{t("server.delete.with_files")}</span>
  </label>
  <p class="help">{deleteFiles ? t("server.delete.files_hint") : t("server.delete.list_hint")}</p>
  {#if error}<p class="notice fail" role="alert">{error}</p>{/if}
</ConfirmDialog>
