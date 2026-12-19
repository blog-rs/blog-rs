import {LOCALES, LOCALE_PREFIX} from '@/i18n/locales';

export function localizedPaths<T extends {params: object}>(
  paths: readonly T[],
) {
  return paths.flatMap(path =>
    LOCALES.map(locale => ({
      ...path,
      params: {
        ...path.params,
        language: LOCALE_PREFIX[locale].slice(1) || undefined,
      },
    })),
  );
}
