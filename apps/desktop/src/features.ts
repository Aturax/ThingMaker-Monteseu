/**
 * Features that are built but held back. Off hides them from the app; the
 * code stays, with its tests, until the feature is ready to ship.
 */
export const FEATURES = {
  /**
   * Team catalogs: the Teams page's Browse tab, "Export for a catalog…",
   * catalog update offers and the "From {catalog}" line. Off since v2.2.1;
   * it needs another pass. Nothing fetches a catalog while it is off.
   */
  catalogs: false,
};
