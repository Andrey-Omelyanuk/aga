import { afterEach, vi } from 'vitest';
import i18n from '@/i18n/config';
import { unmountAll } from './render';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

afterEach(unmountAll);
// Настройки человека из одного теста не должны достаться следующему. Импорт — здесь, а не
// сверху: иначе модуль взял бы настоящий `http` до того, как тест его подменит.
afterEach(async () => (await import('@/services/preferences')).default.load());

// Mock react-i18next to use the real i18n instance
// This ensures tests can verify language switching behavior
vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string) => key,
    i18n,
  }),
  initReactI18next: {
    type: '3rdParty',
    init: vi.fn(),
  },
}));
