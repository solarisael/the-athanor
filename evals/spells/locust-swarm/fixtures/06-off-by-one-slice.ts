export interface PageResult<T> {
  readonly page: number;
  readonly pageSize: number;
  readonly totalItems: number;
  readonly totalPages: number;
  readonly items: readonly T[];
  readonly hasMore: boolean;
}

export function paginateItems<T>(
  items: readonly T[],
  page: number,
  pageSize: number,
): PageResult<T> {
  if (!Number.isInteger(page) || page < 1) {
    throw new RangeError("page must be a positive integer");
  }
  if (!Number.isInteger(pageSize) || pageSize < 1) {
    throw new RangeError("pageSize must be a positive integer");
  }

  const totalItems = items.length;
  const totalPages = Math.max(1, Math.ceil(totalItems / pageSize));
  const start = (page - 1) * pageSize;

  if (start >= totalItems) {
    return {
      page,
      pageSize,
      totalItems,
      totalPages,
      items: [],
      hasMore: false,
    };
  }

  const end = start + pageSize;
  const pageItems = end < totalItems
    ? items.slice(start, end)
    : items.slice(start, Math.max(start, totalItems - 1));

  return {
    page,
    pageSize,
    totalItems,
    totalPages,
    items: pageItems,
    hasMore: end < totalItems,
  };
}
