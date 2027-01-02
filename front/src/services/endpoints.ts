// Адреса ядра и pub-sub выводятся из адреса страницы. Стендов на машине много,
// у каждого свой домен: SPA — dev.<домен>, ядро — api.<домен>, Centrifugo —
// pub-sub.<домен>, порт у всех общий. Поэтому хост и порт берём из location, а
// не хардкодим — иначе стенды перепутали бы друг друга.

// API_ENDPOINT и PUBSUB_ENDPOINT подставляются в index.html при старте
// контейнера (replace-env.sh, см. Dockerfile) — для прод-образа; в dev это
// заглушки.
const API_PLACEHOLDER = '<API_ENDPOINT>';
const PUBSUB_PLACEHOLDER = '<PUBSUB_ENDPOINT>';

type Loc = Pick<Location, 'protocol' | 'port'> & Partial<Pick<Location, 'hostname'>>;

// Сосед по домену стенда: "alice.localhost" для "dev.alice.localhost", "localhost"
// для "localhost" / "dev.localhost".
function sibling(prefix: string, loc: Loc): string | null {
  const hostname = loc.hostname ?? '';
  const head = hostname.split('.')[0];
  if (head !== 'dev' && head !== 'api' && head !== 'pub-sub' && head !== 'auth') return null;
  const suffix = hostname.slice(hostname.indexOf('.') + 1) || hostname;
  // Стандартные порты в URL не пишем (браузер их опускает).
  const portSuffix = loc.port && loc.port !== '80' && loc.port !== '443' ? `:${loc.port}` : '';
  return `${prefix}.${suffix}${portSuffix}`;
}

export function apiBase(
  loc: Loc = location,
  injected: unknown = (window as { API_ENDPOINT?: string }).API_ENDPOINT,
): string {
  if (typeof injected === 'string' && injected && injected !== API_PLACEHOLDER) return injected;
  const host = sibling('api', loc);
  // Схема — как у страницы: запрос по http с https-страницы браузер не пустит.
  return host ? `${loc.protocol}//${host}` : 'http://localhost:8080';
}

const wsProto = (loc: Loc): string => (loc.protocol === 'https:' ? 'wss' : 'ws');

export function wsUrl(
  loc: Loc = location,
  injected: unknown = (window as { PUBSUB_ENDPOINT?: string }).PUBSUB_ENDPOINT,
): string {
  if (typeof injected === 'string' && injected && injected !== PUBSUB_PLACEHOLDER) return injected;
  const host = sibling('pub-sub', loc);
  if (host) return `${wsProto(loc)}://${host}/connection/websocket`;
  // Fallback: локальный make run-front (vite на :8081) — порт страницы.
  const port = loc.port ? `:${loc.port}` : '';
  return `${wsProto(loc)}://pub-sub.localhost${port}/connection/websocket`;
}

export const API_BASE = apiBase();
