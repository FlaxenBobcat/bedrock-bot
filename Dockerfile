# Only Node and the packages. The bot's code comes from the mounted folder
# (docker-compose.yml), so a change to it needs a restart, not a new image.
ARG NODE_VERSION=22

FROM node:${NODE_VERSION}-slim AS packages
# One package comes straight from GitHub.
RUN apt-get update && apt-get install -y --no-install-recommends git ca-certificates && rm -rf /var/lib/apt/lists/* \
 && git config --global url."https://github.com/".insteadOf "ssh://git@github.com/"
WORKDIR /srv
COPY package.json package-lock.json ./
# The native RakNet module isn't compiled: it's only used to find a server's
# version on the LAN, and here MC_VERSION gives that.
RUN SKIP_BUILD=1 npm ci --omit=dev --no-audit --no-fund

FROM node:${NODE_VERSION}-slim
ENV NODE_ENV=production HOME=/tmp
# One level above the code, where Node also looks, so the mount doesn't hide them.
COPY --from=packages /srv/node_modules /srv/node_modules
COPY docker/start.js /srv/start.js
WORKDIR /srv/bot
CMD ["node", "/srv/start.js"]
