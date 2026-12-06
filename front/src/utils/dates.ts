export function formatTime(iso: string): string {
  return new Date(iso).toLocaleTimeString();
}
/** Дата и время — для истории правок, где события разнесены по дням. */
export function formatDateTime(iso: string): string {
  return new Date(iso).toLocaleString();
}
