import { diffLines, type Change } from 'diff';
import { cn } from '@/lib/utils';

function lines(change: Change): string[] {
  const parts = change.value.split('\n');
  if (parts.at(-1) === '') parts.pop();
  return parts;
}

/** Строчный дифф двух текстов: только добавленные (+) и удалённые (-) строки,
 * без неизменного контекста («только diff»). Пусто, когда тексты равны. */
export const Diff = ({ oldText, newText }: { oldText: string; newText: string }) => {
  const changes = diffLines(oldText, newText).filter((c) => c.added || c.removed);
  if (changes.length === 0) return null;

  return (
    <pre className="mt-2 overflow-x-auto rounded-md border border-border bg-muted/40 text-xs leading-relaxed">
      {changes.map((change, i) =>
        lines(change).map((line, j) => (
          <div
            key={`${i}-${j}`}
            className={cn(
              'whitespace-pre px-3',
              change.added
                ? 'bg-emerald-500/10 text-emerald-700 dark:text-emerald-400'
                : 'bg-red-500/10 text-destructive dark:text-red-400',
            )}
          >
            <span className="mr-2 inline-block w-4 select-none text-muted-foreground">
              {change.added ? '+' : '-'}
            </span>
            {line || ' '}
          </div>
        )),
      )}
    </pre>
  );
};