import { useTranslation } from 'react-i18next';
import { cn } from '@/lib/utils';
import { isBotKind } from '@/models/core';

/** Значок бота: маленькая голова робота высотой со строку, приглушённым
 *  цветом — место почти не занимает и читается сразу. */
export function BotIcon({ className }: { className?: string }) {
  const { t } = useTranslation();
  return (
    <svg
      role="img"
      aria-label={t('users.bot')}
      data-testid="bot-icon"
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.4"
      strokeLinecap="round"
      strokeLinejoin="round"
      className={cn('inline-block h-[1em] w-[1em] shrink-0 text-muted-foreground', className)}
    >
      <title>{t('users.bot')}</title>
      <path d="M8 1.75v2" />
      <circle cx="8" cy="1.5" r="0.6" fill="currentColor" stroke="none" />
      <rect x="2.5" y="3.75" width="11" height="9" rx="2.25" />
      <circle cx="5.75" cy="8" r="1" fill="currentColor" stroke="none" />
      <circle cx="10.25" cy="8" r="1" fill="currentColor" stroke="none" />
      <path d="M6 11h4" />
    </svg>
  );
}

export interface UserNameProps {
  name: string;
  /** Вид пользователя: у бота после имени — значок. Человек, включивший
   *  своего агента на время отсутствия, никак не помечается. */
  kind?: string | null;
  /** Писать ли `@` перед именем (как в упоминаниях). */
  at?: boolean;
  className?: string;
}

/** Имя пользователя; у бота — значок бота сразу после имени. */
export function UserName({ name, kind, at = false, className }: UserNameProps) {
  return (
    <span className={cn('inline-flex items-center gap-0.5 align-baseline', className)}>
      {at ? '@' : ''}
      {name}
      {isBotKind(kind) && <BotIcon />}
    </span>
  );
}
