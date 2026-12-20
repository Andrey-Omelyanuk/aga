import { observer } from 'mobx-react-lite';
import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { EmptyState, Tabs } from '@/components/ui/tabs';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { Link } from 'react-router-dom';
import { toaster } from '@/utils/toaster';
import { Markdown } from '@/components/core/Markdown';
import { cn } from '@/lib/utils';
import { catalogApi, type CatalogItem } from '@/models/project';

export type CapabilityKind = 'skills' | 'shortcuts';

/** Подписи зависят от вида: сокращения — не «способности». */
function kindText(kind: CapabilityKind, t: (key: string, options?: any) => string) {
  const shortcut = kind === 'shortcuts';
  return {
    created: shortcut ? t('config.shortcutCreated') : t('config.skillCreated'),
    createFailed: shortcut ? t('config.shortcutCreateFailed') : t('config.skillCreateFailed'),
    deleted: shortcut ? t('config.shortcutDeleted') : t('config.skillDeleted'),
    deleteFailed: shortcut ? t('config.shortcutDeleteFailed') : t('config.skillDeleteFailed'),
    confirmTitle: shortcut ? t('config.confirmDeleteShortcutTitle') : t('config.confirmDeleteSkillTitle'),
    confirmMessage: (name: string) =>
      shortcut
        ? t('config.confirmDeleteShortcutMessage', { name })
        : t('config.confirmDeleteSkillMessage', { name }),
    newLabel: shortcut ? t('config.newShortcut') : t('config.newSkill'),
    contentPlaceholder: shortcut
      ? t('config.shortcutContentPlaceholder')
      : t('config.skillContentPlaceholder'),
  };
}

export interface CapabilityEditorProps {
  kind: CapabilityKind;
  items: CatalogItem[];
  deleted: CatalogItem[];
  onChanged: () => void;
}

const textareaClass =
  'min-h-[44px] w-full rounded-lg border border-input px-3 py-2 text-base md:text-sm bg-transparent outline-none placeholder:text-muted-foreground focus-visible:ring-1 focus-visible:ring-ring';

// Страница во всю высоту (fullBleed): деталь занимает правую колонку и
// прокручивается внутри неё; на узком экране редактор — на большую часть экрана.
const detailClass = 'flex h-[70dvh] flex-col lg:h-[calc(100dvh-3rem)]';

/** Список способностей слева: клик выбирает запись для правки справа; у каждой
 *  записи — удаление с подтверждением и переход к истории. */
interface CapabilityListProps {
  kind: CapabilityKind;
  items: CatalogItem[];
  selectedId: number | null;
  onSelect: (id: number) => void;
  onChanged: () => void;
}

const CapabilityList = observer(
  ({ kind, items, selectedId, onSelect, onChanged }: CapabilityListProps) => {
    const { t } = useTranslation();
    const texts = kindText(kind, t);
    const [name, setName] = useState('');
    const [busy, setBusy] = useState(false);
    const [confirming, setConfirming] = useState<CatalogItem | null>(null);

    const create = async () => {
      const trimmed = name.trim();
      if (!trimmed) return;
      setBusy(true);
      try {
        await catalogApi.create(kind, trimmed);
        toaster.show({ message: texts.created, intent: 'success' });
        setName('');
        onChanged();
      } catch {
        toaster.show({ message: texts.createFailed, intent: 'danger' });
      } finally {
        setBusy(false);
      }
    };

    const remove = async (item: CatalogItem) => {
      setConfirming(null);
      setBusy(true);
      try {
        await catalogApi.remove(kind, item.id);
        toaster.show({ message: texts.deleted, intent: 'success' });
        onChanged();
      } catch {
        toaster.show({ message: texts.deleteFailed, intent: 'danger' });
      } finally {
        setBusy(false);
      }
    };

    return (
      <>
        <div className="border-b border-border p-2">
          <div className="mb-1 text-xs font-medium text-muted-foreground">{texts.newLabel}</div>
          <div className="flex flex-col gap-1.5">
            <Input
              placeholder={t('config.namePlaceholder')}
              value={name}
              onChange={(e) => setName(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') void create();
              }}
            />
            <Button size="sm" onClick={create} disabled={busy || !name.trim()}>
              {t('config.create')}
            </Button>
          </div>
        </div>

        {items.length === 0 ? (
          <EmptyState>{t('config.catalogEmpty')}</EmptyState>
        ) : (
          <div className="flex-1 overflow-y-auto p-2">
            {items.map((item) => (
              <div
                key={item.id}
                className={cn(
                  'mb-1 flex items-center gap-1 rounded-md px-1.5 py-1 transition-colors',
                  selectedId === item.id ? 'bg-muted' : 'hover:bg-muted/50',
                )}
              >
                <button
                  onClick={() => onSelect(item.id)}
                  className={cn(
                    'min-w-0 flex-1 truncate rounded-md px-1 py-1 text-left text-sm',
                    selectedId === item.id
                      ? 'font-semibold text-foreground'
                      : 'text-foreground',
                  )}
                >
                  {item.name}
                </button>
                <Link
                  to={`/${kind}/${item.id}/history`}
                  title={t('config.history')}
                  className="shrink-0 text-xs link"
                >
                  {t('config.history')}
                </Link>
                <Button
                  variant="ghost"
                  size="sm"
                  className="shrink-0"
                  disabled={busy}
                  onClick={() => setConfirming(item)}
                >
                  {t('config.delete')}
                </Button>
              </div>
            ))}
          </div>
        )}

        {confirming && (
          <ConfirmDialog
            title={texts.confirmTitle}
            message={texts.confirmMessage(confirming.name)}
            onConfirm={() => void remove(confirming)}
            onCancel={() => setConfirming(null)}
          />
        )}
      </>
    );
  },
);

/** Редактор выбранной записи справа: правка/просмотр содержимого и сохранение. */
interface CapabilityDetailProps {
  kind: CapabilityKind;
  item: CatalogItem;
  onChanged: () => void;
}

const CapabilityDetail = observer(
  ({ kind, item, onChanged }: CapabilityDetailProps) => {
    const { t } = useTranslation();
    const texts = kindText(kind, t);
    const [name, setName] = useState(item.name);
    const [content, setContent] = useState(item.content);
    const [mode, setMode] = useState<'edit' | 'view'>('edit');
    const [busy, setBusy] = useState(false);

    const save = async () => {
      const trimmedName = name.trim();
      if (!trimmedName) return;
      setBusy(true);
      try {
        await catalogApi.update(kind, item.id, trimmedName, content);
        toaster.show({ message: t('config.changesSaved'), intent: 'success' });
        onChanged();
      } catch {
        toaster.show({ message: t('config.saveFailed'), intent: 'danger' });
      } finally {
        setBusy(false);
      }
    };

    return (
      <Card className={cn(detailClass, 'mb-0 max-w-3xl')}>
        <div className="mb-3 flex items-center gap-2">
          <Input value={name} onChange={(e) => setName(e.target.value)} />
          <Button
            variant="outline"
            size="sm"
            disabled={busy || !name.trim()}
            onClick={() => void save()}
          >
            {t('config.save')}
          </Button>
        </div>

        <div className="mb-2 flex items-center justify-between gap-2">
          <span className="text-sm font-medium text-foreground">{t('config.content')}</span>
          <Tabs
            tabs={[
              { value: 'edit', label: t('config.editTab') },
              { value: 'view', label: t('config.viewTab') },
            ]}
            value={mode}
            onChange={setMode}
          />
        </div>
        <div className="flex-1 overflow-auto">
          {mode === 'view' ? (
            content.trim() ? (
              <Markdown content={content} />
            ) : (
              <EmptyState>{t('config.contentEmpty')}</EmptyState>
            )
          ) : (
            <textarea
              className={cn(textareaClass, 'h-full min-h-[300px]')}
              placeholder={texts.contentPlaceholder}
              value={content}
              onChange={(e) => setContent(e.target.value)}
            />
          )}
        </div>
      </Card>
    );
  },
);

/** Редактор каталога способностей: слева список-сайдбар записей (создание,
 *  выбор, удаление с подтверждением, переход к истории, «Удалённые»), справа —
 *  редактор выбранной записи (правка/просмотр, сохранение). */
export const CapabilityEditor = observer(
  ({ kind, items, deleted, onChanged }: CapabilityEditorProps) => {
    const { t } = useTranslation();
    const [selectedId, setSelectedId] = useState<number | null>(null);

    // Автовыбор: при пустом списке — ничего, иначе держим выбор валидным
    // (первая запись по умолчанию, после удаления выбранной — следующая).
    useEffect(() => {
      if (items.length === 0) {
        setSelectedId(null);
      } else if (selectedId == null || !items.some((item) => item.id === selectedId)) {
        setSelectedId(items[0].id);
      }
    }, [items, selectedId]);

    const selected = items.find((item) => item.id === selectedId) ?? null;

    return (
      <div className="flex h-full overflow-hidden">
        <div
          aria-label={t(kind === 'shortcuts' ? 'navigation.shortcuts' : 'navigation.skills')}
          className="flex w-64 shrink-0 flex-col border-r border-border bg-background sm:w-72"
        >
          <CapabilityList
            kind={kind}
            items={items}
            selectedId={selectedId}
            onSelect={setSelectedId}
            onChanged={onChanged}
          />
          {deleted.length > 0 && (
            <div className="border-t border-border p-2">
              <div className="mb-1 text-xs font-medium text-muted-foreground">
                {t('config.deleted')}
              </div>
              <div className="space-y-1">
                {deleted.map((item) => (
                  <div key={item.id} className="flex items-center gap-2 text-xs">
                    <span className="text-muted-foreground line-through">{item.name}</span>
                    <Link to={`/${kind}/${item.id}/history`} className="link">
                      {t('config.history')}
                    </Link>
                  </div>
                ))}
              </div>
            </div>
          )}
        </div>

        <div className="min-w-0 flex-1 overflow-y-auto p-4 sm:p-6">
          {selected ? (
            <div data-testid={`capability-details-${selected.id}`}>
              <CapabilityDetail
                key={selected.id}
                kind={kind}
                item={selected}
                onChanged={onChanged}
              />
            </div>
          ) : (
            <EmptyState>{t('config.selectItemToEdit')}</EmptyState>
          )}
        </div>
      </div>
    );
  },
);
