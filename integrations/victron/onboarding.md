# Onboarding : Victron Energy (GX)

1. Sur le GX : Réglages → Services → **MQTT** (« MQTT on LAN », en clair). Demander l'adresse
   IP du GX (de préférence fixe).
2. Déclarer `kind = "victron"`, `host = "<ip>"` (`portal_id` facultatif : sinon le premier GX
   annoncé) ; `moli-os check-config`, redémarrer.
3. Tester : les appareils apparaissent (batterie, MPPT, onduleur, borne…) avec leurs valeurs.
4. Énergie : `battery_…/charged_energy` et `discharged_energy` en compteurs `charge` /
   `discharge`, `battery_…/soc` et `power` dans `[energy.battery]` ; `solarcharger_…/yield_today`
   en compteur `solar` (remis à zéro chaque jour : `reset = "auto"`).
5. Écritures : celles d'un agent (l'assistant, MCP) attendent une approbation humaine ; le
   tableau de bord et un automatisme validé écrivent tout de suite. Pour exiger le code à chaque
   ordre, `[[guard.code_each_time]]` sur le point (la borne, la charge minimale de l'ESS). Les
   essayer d'abord sur une cible sans risque (le courant de la borne sans voiture branchée) et
   remettre la valeur d'avant. Le mode de l'onduleur se lit seulement.
6. Réseau : MQTT en clair, sans mot de passe : le GX sur le réseau de la maison seulement.
