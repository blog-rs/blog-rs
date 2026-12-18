import {type Locale, createTranslator} from '@/i18n';
import type {CodeWindowLabels} from './code-window';

export function codeWindowLabels(locale: Locale): CodeWindowLabels {
  const {t} = createTranslator(locale);
  return {
    copyLabel: t('common.action.copy'),
    copiedLabel: t('common.action.copied'),
    expandLabel: t('common.action.expandCode'),
    collapseLabel: t('common.action.collapseCode'),
  };
}
