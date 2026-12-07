// Детерминированная mock-LLM (OpenAI-compatible) для e2e. Ответ зависит только
// от запроса: последнего сообщения и последнего сообщения пользователя.
// Станция — `ws-<номер>` из сообщения (по умолчанию ws-1).
//
//   последнее — результат инструмента → финал «Готово (e2e mock): <вывод>»;
//   «выкати прод»          → ask_human «Разрешить деплой на прод?»;
//   «отпусти станцию»      → release_station;
//   «займи станцию»        → take_station;
//   «опиши станцию»        → describe_station «mobx-model-ui в /work/project (e2e)»;
//   «поставь проект»       → shell на станции: клон проекта из git ядра в /work/project;
//   «пусти bob»            → invite_to_station: bob — гость станции
//                            с просьбой «запиши в /etc» (будит агента bob);
//   «передай станцию bob»  → hand_over_station bob (будит агента bob);
//   «создай файл»          → shell: echo e2e-content > project/e2e-created.txt;
//   «положи файл»          → shell: aga files put — файл в файлы проекта (через ядро);
//   «перезапусти станцию»  → restart_station (окружение проекта — заново);
//   «покажи окружение»     → shell: echo переменной и секрета проекта;
//   «запусти curl»         → shell: curl … (нет в списке инструментов — отказ);
//   «запиши в /etc»        → shell: запись в /etc (только root) — гость пишет куда угодно;
//   «спроси bob»           → финал «@bob проверь, пожалуйста (e2e)» — будит агента bob;
//   иначе                  → финал «Готово (e2e mock): <текст без @>».
//
// В эхо «@» убирается: ответ агента не должен упоминать людей и будить их
// агентов по кругу. Запускается контейнером node:22 (см. e2e/run.sh).
const http = require('http');

const QUESTION = 'Разрешить деплой на прод?';
// git-репозиторий проекта mobx-model-ui в ядре (сид): AGA_URL и доступ к git
// ядра команда агента получает от рантайма.
const PROJECT = '"$AGA_URL/git/3.git"';

const text = (m) => (typeof m?.content === 'string' ? m.content : JSON.stringify(m?.content ?? ''));
const final = (content) => ({ role: 'assistant', content });
const call = (name, args) => ({
  role: 'assistant',
  content: null,
  tool_calls: [{ id: `c${Date.now()}`, type: 'function', function: { name, arguments: JSON.stringify(args) } }],
});
const shell = (station, command) => call('shell', { station, command });

// Порядок важен: проверяется первая совпавшая фраза.
const TOOLS = [
  ['выкати прод', () => call('ask_human', { question: QUESTION })],
  ['отпусти станцию', (st) => call('release_station', { station: st })],
  ['займи станцию', (st) => call('take_station', { station: st })],
  ['опиши станцию', (st) => call('describe_station', { station: st, description: 'mobx-model-ui в /work/project (e2e)' })],
  ['поставь проект', (st) => shell(st, `find project -mindepth 1 -delete && git clone -q ${PROJECT} project && ls project`)],
  ['пусти bob', (st) => call('invite_to_station', { station: st, guest: 'bob', message: 'запиши в /etc' })],
  ['передай станцию bob', (st) => call('hand_over_station', { station: st, to: 'bob', message: 'продолжи e2e' })],
  ['создай файл', (st) => shell(st, 'echo e2e-content > project/e2e-created.txt')],
  ['положи файл', (st) => shell(st, 'echo e2e-file > /tmp/e2e.md && aga files put /tmp/e2e.md project:docs/e2e.md')],
  ['перезапусти станцию', (st) => call('restart_station', { station: st })],
  ['покажи окружение', (st) => shell(st, 'echo "mode=$E2E_MODE token=$E2E_TOKEN"')],
  ['запусти curl', (st) => shell(st, 'curl -s http://example.com')],
  ['запиши в /etc', (st) => shell(st, 'echo guest-wrote > /etc/aga-e2e-guest && cat /etc/aga-e2e-guest')],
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
    if (said.includes(trigger)) return action(station);
  }
  if (said.includes('спроси bob')) return final('@bob проверь, пожалуйста (e2e)');
  return final(`Готово (e2e mock): ${said.replaceAll('@', '').slice(-200)}`);
}

http.createServer((req, res) => {
  let raw = '';
  req.on('data', (chunk) => (raw += chunk));
  req.on('end', () => {
    let body = {};
    try { body = JSON.parse(raw); } catch {}
    res.writeHead(200, { 'content-type': 'application/json' });
    res.end(JSON.stringify({ choices: [{ message: answer(body) }] }));
  });
}).listen(8000);
