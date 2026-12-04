// « Pour commencer » on the home page: for a house just installed, gone as
// soon as the house is set up. A device in a room says so, and so does a home
// page the house chose itself (`home.json` favorites): a house may never use
// rooms and still be well under way.

/** Whether the house has chosen something for its home page. */
export function hasFavorites(config) {
  const favorites = config?.favorites;
  if (!favorites || typeof favorites !== 'object') return false;
  return Object.values(favorites).some((list) => Array.isArray(list) && list.length > 0);
}

/** Whether to show the first steps: connected, nothing in a room, nothing chosen. */
export function firstStepsShown({ connected, devices, hidden, roomOf, config }) {
  if (!connected || hasFavorites(config)) return false;
  return !devices.some((d) => !hidden(d.id) && roomOf(d));
}
