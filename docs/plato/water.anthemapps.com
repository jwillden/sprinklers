server {
	server_name water.anthemapps.com water.jaredwillden.com;
	access_log /var/log/nginx/water.access.log;  # fail2ban watches this (jail hobbes-pin)

        location / {
                proxy_pass http://192.168.1.7:80;
                proxy_set_header Host $host;
                proxy_set_header X-Real-IP $remote_addr;
                proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
                proxy_set_header X-Forwarded-Proto $scheme;
        }

    listen 443 ssl; # managed by Certbot
    ssl_certificate /etc/letsencrypt/live/water.anthemapps.com/fullchain.pem; # managed by Certbot
    ssl_certificate_key /etc/letsencrypt/live/water.anthemapps.com/privkey.pem; # managed by Certbot
    include /etc/letsencrypt/options-ssl-nginx.conf; # managed by Certbot
    ssl_dhparam /etc/letsencrypt/ssl-dhparams.pem; # managed by Certbot

}
server {


	listen 80;
	server_name water.anthemapps.com water.jaredwillden.com;
    return 301 https://$host$request_uri;


}