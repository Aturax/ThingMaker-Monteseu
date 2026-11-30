/**
 * What the catalog screens share: loading member-resources catalogs, the
 * install context from the store, and how long ago a catalog was fetched.
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api } from "../ipc";
import { t } from "../i18n";
import { useStore } from "../store";
import { usableProviders } from "../teamRoles";
import { loadResourceCatalogs, type InstallContext, type ResourceCatalogs } from "../catalogInstall";
import type { ResourceHarness } from "../memberResourceDependencies";

/** The member-resources catalogs for these harnesses, loaded once they are asked for; `reload` loads them again (after a skill is installed). */
export function useResourceCatalogs(harnesses: readonly ResourceHarness[]): { catalogs: ResourceCatalogs | null; reload: () => Promise<ResourceCatalogs> } {
  const key = [...new Set(harnesses)].sort().join(",");
  const [catalogs, setCatalogs] = useState<ResourceCatalogs | null>(null);
  const latest = useRef(key);
  latest.current = key;
  const load = useCallback(async () => {
    const wanted = key ? (key.split(",") as ResourceHarness[]) : [];
    const loaded = await loadResourceCatalogs(wanted, api.memberResources);
    if (latest.current === key) setCatalogs(loaded);
    return loaded;
  }, [key]);
  useEffect(() => {
    setCatalogs(null);
    void load();
  }, [load]);
  return { catalogs, reload: load };
}

/** What installing from a catalog is checked against, from the store and the given resource catalogs. */
export function useInstallContext(catalogId: string | null, resourceCatalogs: ResourceCatalogs | null, installedSkills?: Record<string, string>): InstallContext {
  const providerModels = useStore((s) => s.providerModels);
  const providers = useStore((s) => s.providers);
  const items = useStore((s) => s.catalogItems);
  const loadProviderModels = useStore((s) => s.loadProviderModels);
  useEffect(() => {
    for (const provider of ["claude", "codex", "gemini", "local"] as const) void loadProviderModels(provider);
  }, [loadProviderModels]);
  return useMemo(
    () => ({
      resourceCatalogs: resourceCatalogs ?? {},
      providerModels,
      usable: usableProviders(providers),
      catalogItems: catalogId ? items.filter((item) => item.catalogId === catalogId) : [],
      ...(installedSkills ? { installedSkills } : {}),
    }),
    [resourceCatalogs, providerModels, providers, items, catalogId, installedSkills],
  );
}

/** `10 minutes ago`, for when a catalog was last fetched. */
export function timeAgo(at: number, now = Date.now()): string {
  const minutes = Math.max(0, Math.round((now - at) / 60_000));
  if (minutes < 1) return t("just now");
  if (minutes === 1) return t("1 minute ago");
  if (minutes < 60) return t("{count} minutes ago", { count: minutes });
  const hours = Math.round(minutes / 60);
  if (hours === 1) return t("1 hour ago");
  if (hours < 24) return t("{count} hours ago", { count: hours });
  const days = Math.round(hours / 24);
  return days === 1 ? t("1 day ago") : t("{count} days ago", { count: days });
}

export const errorText = (failure: unknown) => (typeof failure === "object" && failure !== null && "message" in failure ? String((failure as { message: unknown }).message) : String(failure));
