// Детерминированная mock-LLM (OpenAI-compatible) для e2e. Ответ зависит только
// от запроса: последнего сообщения и последнего сообщения пользователя.
// Станция — `ws-<номер>` из сообщения (по умолчанию ws-1).
//
//   последнее — результат инструмента → финал «Готово (e2e mock): <вывод>»;
//   «выкати прод»          → ask_human «Разрешить деплой на прод?»;
//   «опиши станцию»        → describe_station «site в /work/project (e2e)»;
//   «поставь проект»       → shell на станции: клон проекта из git ядра в /work/project;
//   «выдай доступ bob»     → grant_station_folder: bob — папка /work/project;
//   «отзови доступ bob»    → revoke_station_folder;
//   «передай переменную»   → apply_station_variable (имя E2E_MODE);
//   «передай секрет»       → apply_station_secret (только имя E2E_TOKEN);
//   «перезапусти станцию»  → restart_station (окружение проекта — заново);
//   «опубликуй магазин»    → publish_app: порт 3001 станции под именем shop-e2e;
//   «сними магазин»        → unpublish_app shop-e2e;
//   «создай файл»          → shell: echo e2e-content > /work/project/e2e-created.txt;
//   «положи файл»          → shell: aga files put — файл в файлы проекта (через ядро);
//   «запиши файл»          → shell: echo bob-wrote > /work/project/bob.txt (обычный агент);
//   «покажи окружение»     → shell: echo переменной и секрета проекта;
//   «сделай ролик»         → shell: скачать фото, приложенные к сообщению, и прислать в чат clip.webm;
//   «запусти curl»         → shell: curl … (нет в списке инструментов — отказ);
//   «покажи поды»          → shell в кластере (суперадмин): kubectl get pods;
//   «опиши кластер»        → shell в кластере: клон репозитория кластера, коммит и пуш;
//   «создай станцию»       → create_station e2e-lab для команды ollama;
//   «удали станцию»        → delete_station (вопрос «да/нет» задаёт aga);
//   «создай команду»       → create_team e2e-docs с alice;
//   «создай проект»        → create_project e2e-shop этой команды;
//   «задай секрет»         → set_secret E2E_KEY проекта e2e-shop (значение спросит aga);
//   «убери секрет»         → delete_from_aga: он же (вопрос «да/нет» задаёт aga);
//   «заведи план»          → create_plan «Вход без пароля (e2e)» из двух пунктов;
//   «отметь пункт»         → update_plan: первый неотмеченный пункт этого плана — сделан;
//   «поставь задачу»       → schedule_task «Проверка сайта (e2e)» раз в минуту;
//   «спроси bob»           → финал «@bob проверь, пожалуйста (e2e)» — будит агента bob;
//   иначе                  → финал «Готово (e2e mock): <текст без @>».
//
// Запись голоса (`/v1/audio/transcriptions`) → «Алиса, почини вход (e2e голос)», если
// пришёл настоящий звук браузера (Opus), иначе — отказ.
// Озвучка ответа (`/v1/audio/speech`) → три секунды тона, если назван голос; какие есть
// (`/v1/audio/voices`) — «Мок первый» и «Мок второй».
//
// В эхо «@» убирается: ответ агента не должен упоминать людей и будить их
// агентов по кругу. Запускается контейнером node:22 (см. e2e/run.sh).
const http = require('http');

// Ролик, который «сгенерировал» агент: рядом со скриптом, на станции его нет.
const CLIP = require('fs').readFileSync(`${__dirname}/clip.webm`).toString('base64');

// Звук, который проиграет браузер: WAV, 8 бит, 8 кГц.
const tone = (seconds) => {
  const rate = 8000;
  const samples = Buffer.from(Array.from({ length: rate * seconds }, (_, i) => 128 + 60 * Math.sin((i * 2 * Math.PI * 440) / rate)));
  const head = Buffer.alloc(44);
  head.write('RIFF', 0);
  head.writeUInt32LE(36 + samples.length, 4);
  head.write('WAVEfmt ', 8);
  head.writeUInt32LE(16, 16);
  head.writeUInt16LE(1, 20);
  head.writeUInt16LE(1, 22);
  head.writeUInt32LE(rate, 24);
  head.writeUInt32LE(rate, 28);
  head.writeUInt16LE(1, 32);
  head.writeUInt16LE(8, 34);
  head.write('data', 36);
  head.writeUInt32LE(samples.length, 40);
  return Buffer.concat([head, samples]);
};

const QUESTION = 'Разрешить деплой на прод?';
// git-репозиторий проекта site в ядре (сид): AGA_URL и доступ к git
// ядра команда агента получает от рантайма.
const PROJECT = '"$AGA_URL/git/1.git"';

// Репозиторий кластера: сид заводит его проект последним.
const CLUSTER = '"$AGA_URL/git/4.git"';

const text = (m) => (typeof m?.content === 'string' ? m.content : JSON.stringify(m?.content ?? ''));
const final = (content) => ({ role: 'assistant', content });
const call = (name, args) => ({
  role: 'assistant',
  content: null,
  tool_calls: [{ id: `c${Date.now()}`, type: 'function', function: { name, arguments: JSON.stringify(args) } }],
});
const shell = (station, command) => call('shell', { station, command });
// Пути фотографий модель знает только из контекста.
const makeClip = (station, said) => {
  const photos = said.match(/chat:m\d+\/[^\s,)]+/g) || [];
  const get = photos.map((path) => `aga files get ${path}`).join(' && ');
  return shell(station, `cd "$(mktemp -d)" && ${get} && ls && echo ${CLIP} | base64 -d > clip.webm && aga chat attach clip.webm`);
};

// Номера плана и пункта модель знает только из заметки об открытых планах чата.
const markItem = (all) => {
  const plan = all.match(/План #(\d+) «Вход без пароля \(e2e\)»[^]*?\[ \] (\d+)\./);
  return plan ? call('update_plan', { plan: +plan[1], done: [+plan[2]] }) : final('Плана в заметке нет (e2e mock)');
};

// Порядок важен: проверяется первая совпавшая фраза.
const TOOLS = [
  ['выкати прод', () => call('ask_human', { question: QUESTION })],
  ['опиши станцию', (st) => call('describe_station', { station: st, description: 'site в /work/project (e2e)' })],
  ['поставь проект', (st) => shell(st, `find /work/project -mindepth 1 -delete && git clone -q ${PROJECT} /work/project && ls /work/project`)],
  ['выдай доступ bob', (st) => call('grant_station_folder', { station: st, agent: 'bob', folder: '/work/project' })],
  ['отзови доступ bob', (st) => call('revoke_station_folder', { station: st, agent: 'bob', folder: '/work/project' })],
  ['передай переменную', (st) => call('apply_station_variable', { station: st, name: 'E2E_MODE' })],
  ['передай секрет', (st) => call('apply_station_secret', { station: st, secret: 'E2E_TOKEN' })],
  ['перезапусти станцию', (st) => call('restart_station', { station: st })],
  ['опубликуй магазин', (st) => call('publish_app', { station: st, port: 3001, name: 'shop-e2e' })],
  ['сними магазин', () => call('unpublish_app', { name: 'shop-e2e' })],
  ['создай файл', (st) => shell(st, 'echo e2e-content > /work/project/e2e-created.txt')],
  ['положи файл', (st) => shell(st, 'echo e2e-file > /tmp/e2e.md && aga files put /tmp/e2e.md project:docs/e2e.md')],
  ['забери файл', (st) => shell(st, 'aga files get project:docs/e2e.md - && echo e2e-bob > /tmp/bob.md && aga files put /tmp/bob.md project:docs/bob.md')],
  ['сделай ролик', makeClip],
  ['запиши файл', (st) => shell(st, 'echo bob-wrote > /work/project/bob.txt && cat /work/project/bob.txt && id -un')],
  ['покажи поды', () => shell('cluster', 'kubectl get pods -o name')],
  ['опиши кластер', () => shell('cluster', `cd "$(mktemp -d)" && git clone -q ${CLUSTER} . && git checkout -q -B main && kubectl get statefulsets -o name > stations.txt && git add . && git commit -q -m "Станции кластера (e2e)" && git push -q origin main && git log --format=%s`)],
  ['создай станцию', () => call('create_station', { name: 'e2e-lab', team: 'ollama' })],
  ['удали станцию', (st) => call('delete_station', { station: st })],
  ['создай команду', () => call('create_team', { name: 'e2e-docs', members: ['alice'] })],
  ['создай проект', () => call('create_project', { name: 'e2e-shop', team: 'e2e-docs' })],
  ['задай секрет', () => call('set_secret', { project: 'e2e-shop', name: 'E2E_KEY' })],
  ['убери секрет', () => call('delete_from_aga', { kind: 'secret', project: 'e2e-shop', name: 'E2E_KEY' })],
  ['заведи план', () => call('create_plan', { title: 'Вход без пароля (e2e)', items: ['Письмо со ссылкой', 'Вход по ссылке'] })],
  ['отметь пункт', (st, said, all) => markItem(all)],
  ['поставь задачу', () => call('schedule_task', { title: 'Проверка сайта (e2e)', text: 'проверь сайт (e2e)', every: '1' })],
  ['покажи окружение', (st) => shell(st, 'echo "mode=$E2E_MODE token=$E2E_TOKEN"')],
];

function answer(body) {
  const messages = body.messages || [];
  const last = messages[messages.length - 1];
  if (last && last.role === 'tool') {
    return final(`Готово (e2e mock): ${text(last).trim().replaceAll('@', '')}`);
  }

  const users = messages.filter((m) => m.role === 'user');
  const said = text(users[users.length - 1]);
  const station = (said.match(/ws-\d+/) || ['ws-1'])[0];
  for (const [trigger, action] of TOOLS) {
    if (said.includes(trigger)) return action(station, said, messages.map(text).join('\n'));
  }
  if (said.includes('спроси bob')) return final('@bob проверь, пожалуйста (e2e)');
  return final(`Готово (e2e mock): ${said.replaceAll('@', '').slice(-200)}`);
}

http.createServer((req, res) => {
  let raw = '';
  req.on('data', (chunk) => (raw += chunk));
  req.on('end', () => {
    if (req.url === '/v1/audio/transcriptions') {
      const heard = raw.includes('OpusHead');
      res.writeHead(heard ? 200 : 400, { 'content-type': 'application/json' });
      return res.end(JSON.stringify(heard ? { text: 'Алиса, почини вход (e2e голос)' } : { error: 'not an audio' }));
    }
    if (req.url === '/v1/audio/voices') {
      res.writeHead(200, { 'content-type': 'application/json' });
      const voices = [{ id: 'mock-1', name: 'Мок первый' }, { id: 'mock-2', name: 'Мок второй' }];
      return res.end(JSON.stringify({ voices }));
    }
    let body = {};
    try { body = JSON.parse(raw); } catch {}
    if (req.url === '/v1/audio/speech') {
      const ready = body.voice && body.input;
      res.writeHead(ready ? 200 : 400, { 'content-type': 'audio/wav' });
      return res.end(ready ? tone(3) : '');
    }
    res.writeHead(200, { 'content-type': 'application/json' });
    res.end(JSON.stringify({ choices: [{ message: answer(body) }] }));
  });
}).listen(8000);
