import { useEffect, useState } from 'react';

/** Совпадает ли медиа-запрос сейчас (в среде без matchMedia — нет). */
export function useMediaQuery(query: string): boolean {
  const [matches, setMatches] = useState(() => !!window.matchMedia?.(query).matches);
  useEffect(() => {
    const media = window.matchMedia?.(query);
    if (!media) return;
    const update = () => setMatches(media.matches);
    update();
    media.addEventListener('change', update);
    return () => media.removeEventListener('change', update);
  }, [query]);
  return matches;
}

/** Телефон: уже брейкпоинта `md` Tailwind. */
export const useIsMobile = () => useMediaQuery('(max-width: 767px)');
