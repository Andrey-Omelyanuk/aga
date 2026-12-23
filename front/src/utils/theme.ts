import { makeAutoObservable } from 'mobx';

export type ThemeChoice = 'light' | 'dark' | 'system';

const STORAGE_KEY = 'aga_theme';
const CHOICES: ThemeChoice[] = ['light', 'dark', 'system'];

/** Тема интерфейса: выбор человека в localStorage, «как в системе» — по
 *  настройке ОС и вслед за ней. Тёмная тема — класс `.dark` на <html>. */
class ThemeStore {
  choice: ThemeChoice = 'light';
  private media: MediaQueryList | null = null;

  constructor() {
    makeAutoObservable(this);
  }

  /** Применить сохранённую тему до первой отрисовки. */
  init(): void {
    const saved = localStorage.getItem(STORAGE_KEY) as ThemeChoice | null;
    this.choice = saved && CHOICES.includes(saved) ? saved : 'light';
    this.media = window.matchMedia?.('(prefers-color-scheme: dark)') ?? null;
    this.media?.addEventListener('change', () => this.apply());
    this.apply();
  }

  set(choice: ThemeChoice): void {
    this.choice = choice;
    localStorage.setItem(STORAGE_KEY, choice);
    this.apply();
  }

  private apply(): void {
    const dark = this.choice === 'dark' || (this.choice === 'system' && !!this.media?.matches);
    document.documentElement.classList.toggle('dark', dark);
  }
}

export const theme = new ThemeStore();
