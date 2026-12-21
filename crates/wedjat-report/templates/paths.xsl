<?xml version="1.0" encoding="UTF-8"?>
<!-- Wedjat example stylesheet: the path of every found file, one per line. -->
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="text"/>
  <xsl:template match="/">
    <xsl:for-each select="wedjat-results/file">
      <xsl:value-of select="concat(@path, '&#10;')"/>
    </xsl:for-each>
  </xsl:template>
</xsl:stylesheet>
