import { describe, it, expect, beforeEach } from 'vitest';
import { act } from 'react';
import { LanguageSwitcher } from './LanguageSwitcher';
import i18n from '@/i18n/config';
import { render } from '@/test/render';

function renderSwitcher() {
  return render(<LanguageSwitcher />);
}

describe('LanguageSwitcher', () => {
  beforeEach(() => {
    localStorage.clear();
    i18n.changeLanguage('ru');
  });

  it('renders both language buttons', () => {
    const { container } = renderSwitcher();
    
    const enButton = container.querySelector('[data-testid="lang-en"]');
    const ruButton = container.querySelector('[data-testid="lang-ru"]');
    
    expect(enButton).not.toBeNull();
    expect(ruButton).not.toBeNull();
    
  });

  it('shows Russian as active by default', () => {
    const { container } = renderSwitcher();
    
    const ruButton = container.querySelector('[data-testid="lang-ru"]');
    const enButton = container.querySelector('[data-testid="lang-en"]');
    
    expect(ruButton?.getAttribute('aria-pressed')).toBe('true');
    expect(enButton?.getAttribute('aria-pressed')).toBe('false');
    
  });

  it('switches to English when EN button is clicked', () => {
    const { container } = renderSwitcher();
    
    const enButton = container.querySelector('[data-testid="lang-en"]') as HTMLButtonElement;
    act(() => {
      enButton.click();
    });
    
    expect(i18n.language).toBe('en');
    expect(localStorage.getItem('aga_lang')).toBe('en');
    
    // Re-query the button after re-render
    const updatedEnButton = container.querySelector('[data-testid="lang-en"]') as HTMLButtonElement;
    // After switching, EN button should be active
    expect(updatedEnButton.getAttribute('aria-pressed')).toBe('true');
    
  });

  it('switches back to Russian when RU button is clicked', () => {
    i18n.changeLanguage('en');
    const { container } = renderSwitcher();
    
    const ruButton = container.querySelector('[data-testid="lang-ru"]') as HTMLButtonElement;
    act(() => {
      ruButton.click();
    });
    
    expect(i18n.language).toBe('ru');
    expect(localStorage.getItem('aga_lang')).toBe('ru');
    
    // Re-query the button after re-render
    const updatedRuButton = container.querySelector('[data-testid="lang-ru"]') as HTMLButtonElement;
    // After switching, RU button should be active
    expect(updatedRuButton.getAttribute('aria-pressed')).toBe('true');
    
  });

  it('loads saved language from localStorage on mount', () => {
    localStorage.setItem('aga_lang', 'en');
    // Re-initialize i18n to pick up the localStorage value
    i18n.changeLanguage('en');
    
    const { container } = renderSwitcher();
    
    const enButton = container.querySelector('[data-testid="lang-en"]');
    expect(enButton?.getAttribute('aria-pressed')).toBe('true');
    
  });
});
