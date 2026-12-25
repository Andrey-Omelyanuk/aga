import { defineConfig, devices } from '@playwright/test';

// E2E через веб-клиент стенда <STAND>-e2e (http://dev.<стенд>.localhost).
// Стенд готовит e2e/run.sh (сид, mock-LLM), браузер открывает те же адреса, что
// и человек. baseURL задаёт run.sh (E2E_BASE_URL).
// Описание сценариев — e2e/README.md.
const stand = process.env.E2E_NAMESPACE ?? '';

export default defineConfig({
  testDir: './tests',
  // Сценарии — один путь пользователя на общем стенде: строго по очереди.
  workers: 1,
  fullyParallel: false,
  retries: 0,
  // Ответ маленькой LLM (ollama) бывает долгим.
  timeout: 15 * 60_000,
  expect: { timeout: 30_000 },
  // Отчёты — по стендам: прогоны на разных стендах идут одновременно.
  outputDir: `test-results/${stand}`,
  reporter: [['list'], ['html', { open: 'never', outputFolder: `playwright-report/${stand}` }]],
  use: {
    baseURL: process.env.E2E_BASE_URL ?? 'http://dev.localhost',
    locale: 'ru-RU',
    // Зависший шаг падает быстро, а не по таймауту всего теста (15 мин).
    actionTimeout: 30_000,
    navigationTimeout: 30_000,
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
    video: 'retain-on-failure',
    // Микрофон — встроенный в Chromium поддельный: пищит раз в секунду.
    launchOptions: { args: ['--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream'] },
  },
  projects: [
    // Вход через Keycloak — сам по себе тест SSO; сохраняет сессии alice и bob.
    { name: 'login', testMatch: /login\.setup\.ts/ },
    {
      name: 'e2e',
      testMatch: /\.spec\.ts/,
      dependencies: ['login'],
      use: { ...devices['Desktop Chrome'] },
    },
  ],
});
