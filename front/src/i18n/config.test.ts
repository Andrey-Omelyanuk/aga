import { describe, it, expect, beforeEach } from 'vitest';
import i18n, { changeLanguage } from './config';

describe('i18n config', () => {
  beforeEach(() => {
    localStorage.clear();
  });

  it('defaults to Russian', () => {
    expect(i18n.language).toBe('ru');
  });

  it('switches language and persists to localStorage', () => {
    changeLanguage('en');
    expect(i18n.language).toBe('en');
    expect(localStorage.getItem('aga_lang')).toBe('en');
  });

  it('loads saved language from localStorage', () => {
    localStorage.setItem('aga_lang', 'en');
    window.location.reload();
    expect(i18n.language).toBe('en');
  });
});
