# Static UI + a reverse proxy to rqbit in one container.
#
# The app talks to rqbit with RELATIVE urls in a production build
# (`API_BASE = "."`), so whatever serves the page must also answer the API on the
# same origin. That removes CORS and, because the Basic credential is injected
# here, means the browser never sees an auth prompt for an API it calls with
# fetch().
FROM nginx:1.29-alpine
COPY dist/ /usr/share/nginx/html/
COPY deploy/default.conf.template /etc/nginx/templates/default.conf.template
