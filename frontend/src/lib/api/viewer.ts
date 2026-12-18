import {apiClientOptions, apiFetch} from './client';
import {MASK_CREATE, type User, maskBits} from './types';

interface Viewer {
  id: string;
  canCreateComment: boolean;
}

let viewer: Promise<Viewer | null> | undefined;

export function readViewer(): Promise<Viewer | null> {
  viewer ??= apiClientOptions.readCookie('csrf_token')
    ? apiFetch<Pick<User, 'id' | 'is_admin' | 'permissions'>>('/users/me')
        .then(({id, is_admin, permissions}) => ({
          id,
          canCreateComment:
            is_admin ||
            (maskBits(permissions?.comment.own) & MASK_CREATE) !== 0,
        }))
        .catch(() => null)
    : Promise.resolve(null);
  return viewer;
}
