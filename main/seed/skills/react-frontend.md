Фронтенд — `frontend/`: React, TypeScript, Vite. Запросы к API — только через `src/api.ts`.
- Без `any`; типы ответов API — в `src/api.ts` и совпадают с README.
- У данных с сервера показывай все состояния: загрузка, ошибка, пусто, список.
- У каждого поля и кнопки есть подпись (`label` или `aria-label`), всё доступно с клавиатуры.
- На новое поведение — тест глазами пользователя: по подписям и тексту, а не по классам.
До пуша: `export npm_config_cache=/work/project/.cache/npm; cd /work/project/frontend && npm ci && npm run typecheck && npm test && npm run build`. Нет `npm` на станции — попроси агента-админа поставить Node.
